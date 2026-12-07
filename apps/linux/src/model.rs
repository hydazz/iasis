//! Presentation rules shared by the window, the tray and the Activity window. They match the
//! macOS app's `Device.swift` and `OperationRun.swift`.

use std::cmp::Ordering;

use chrono::{DateTime, Utc};
use iasis_api::{
    AppleMode, EraseVerdict, Hint, HubView, Image, JobRecord, Offer, Operation, OperationRun,
    OperationStep, Planned, Port, PortPower, PortView, PowerSource, Prerequisite, Progress,
    Release, Request, RestoreOptions, RestorePhase, Selection, SetupChoices, SharingPort, State,
    StepKind, StepState, Target, Usb, UsbLink,
};

use crate::locales;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceId {
    pub hub: String,
    pub port: u8,
}

/// One port of one hub and what is on it.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub hub_title: String,
    pub hub: String,
    pub session: Option<u32>,
    pub port: PortView,
    pub sharing: Option<SharingPort>,
    pub sharing_enabled: bool,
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
        } else if self.port.hint == Some(Hint::Identifying) {
            "Identifying…".into()
        } else {
            "Unknown Device".into()
        }
    }

    pub fn short_name(&self) -> String {
        short_name(&self.name()).to_owned()
    }

    /// The device-kind icon, for a port the agent has named.
    pub fn kind(&self) -> Option<&'static str> {
        self.port.device.as_deref().map(kind_icon)
    }

    pub fn state(&self) -> Option<&'static str> {
        Some(match self.port.mode? {
            AppleMode::Dfu | AppleMode::KisDfu => "DFU",
            AppleMode::PortDfu => "Port DFU",
            AppleMode::Recovery => "Recovery",
            AppleMode::Kis => "Debug USB",
            AppleMode::Restore => "Restore",
            AppleMode::Booted => "Booted",
        })
    }

    /// Matches the hexadecimal ECID shown in Apple Configurator.
    pub fn ecid(&self) -> Option<String> {
        let ecid = u64::from_str_radix(self.port.ecid.as_deref()?, 16).ok()?;
        Some(format!("0x{ecid:X}"))
    }

    pub fn note(&self) -> Option<Note> {
        if let Some(attention) = self.attention() {
            return Some(attention);
        }
        if self.port.hint.is_some()
            || self.run().is_some_and(in_progress)
            || self.port.mode == Some(AppleMode::Booted)
        {
            return None;
        }
        self.state().map(Note::new)
    }

    pub fn attention(&self) -> Option<Note> {
        if let Some(fault) = &self.port.fault {
            return Some(Note {
                alert: true,
                ..Note::new(fault)
            });
        }
        Note::from_hint(self.port.hint?, self.run())
    }

    pub fn mark(&self) -> Mark {
        if let Some(run) = self.run() {
            return run_mark(run, self.port.awaiting.is_some());
        }
        match self.port.job.map(|job| job.phase) {
            Some(RestorePhase::Preparing | RestorePhase::Running) => Mark::Progress(None),
            Some(RestorePhase::Failed) => Mark::Failed,
            Some(RestorePhase::Unconfirmed) => Mark::Unconfirmed,
            Some(RestorePhase::Reported) | None => Mark::None,
        }
    }

    pub fn activity(&self) -> Option<String> {
        if let Some(activity) = self.run().and_then(run_activity) {
            return Some(activity);
        }
        let job = self.port.job?;
        phase_title(job.phase, job.operation)
    }

    pub fn restore_target(&self) -> Option<Target> {
        Some(Target {
            port: Port::try_from(self.port.number).ok()?,
            generation: self.port.generation,
            ecid: self
                .port
                .ecid
                .as_deref()
                .and_then(|ecid| u64::from_str_radix(ecid, 16).ok()),
        })
    }

    pub fn is_apple(&self) -> bool {
        // Without USB, the agent only names Apple devices.
        self.port.usb == Some(Usb::Apple)
            || self.port.ecid.is_some()
            || self.port.model.is_some()
            || (self.port.usb == Some(Usb::Absent) && self.port.device.is_some())
    }

    pub fn appears_in_status_menu(&self) -> bool {
        self.is_present() || !self.port.enabled || self.run().is_some_and(in_progress)
    }

    pub fn menu_subtitle(&self) -> Option<String> {
        let note = || self.note().map(|note| note.text);
        if self.mark() == Mark::None {
            note()
        } else {
            self.activity().or_else(note)
        }
    }
}

/// The one note after a device's name: a fault, the agent's hint or the Apple mode.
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

    fn with_detail(text: &str, detail: &str) -> Self {
        Self {
            detail: Some(detail.to_owned()),
            ..Self::new(text)
        }
    }

    fn from_hint(hint: Hint, run: Option<&OperationRun>) -> Option<Self> {
        Some(match hint {
            Hint::Identifying => return None,
            Hint::Restarting => Self::new("Restarting"),
            Hint::EnteringDfu => Self::new("Entering DFU"),
            Hint::DfuNotConfirmed => Self::with_detail(
                "DFU Not Confirmed",
                "The host hasn't detected the device in DFU. Check the data cable and DFU port, or put the device in DFU manually.",
            ),
            Hint::WaitingForImage => Self::with_detail(
                "Waiting for Image",
                "Installation starts when the image finishes downloading.",
            ),
            Hint::ContinueOnDevice => Self {
                detail: run.and_then(|run| {
                    run.steps
                        .iter()
                        .find(|step| step.state == StepState::OnDevice)?
                        .error
                        .clone()
                }),
                ..Self::new("Continue on Device")
            },
            Hint::WaitingForPower => Self::with_detail(
                "Waiting for Power",
                "Disconnect some devices or give the hub more power. If a supply is already connected, use one with a higher power rating.",
            ),
            Hint::Unlock => Self::new("Unlock to Identify Device"),
            Hint::NotDfuPort => Self::with_detail(
                "Not the DFU Port",
                "Connect the cable to the Mac's DFU port to enter DFU or restore.",
            ),
        })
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

pub fn operation_title(operation: Operation) -> &'static str {
    match operation {
        Operation::Restore => "Restore",
        Operation::Revive => "Revive",
    }
}

fn phase_title(phase: RestorePhase, operation: Operation) -> Option<String> {
    Some(match phase {
        RestorePhase::Preparing => "Preparing".into(),
        RestorePhase::Running => match operation {
            Operation::Restore => "Restoring".into(),
            Operation::Revive => "Reviving".into(),
        },
        RestorePhase::Reported => return None,
        RestorePhase::Failed => format!("{} Failed", operation_title(operation)),
        RestorePhase::Unconfirmed => format!("{} Outcome Unknown", operation_title(operation)),
    })
}

/// Capture the hub session and port generation so replacements cannot inherit pending actions.
pub fn selections(devices: &[&Device]) -> Option<Vec<Selection>> {
    let mut hubs: Vec<Selection> = Vec::new();
    for device in devices {
        let session = device.session?;
        let target = device.restore_target()?;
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
    pub title: String,
    pub devices: Vec<Device>,
}

pub fn display_name(hub: &HubView) -> &str {
    if hub.name.is_empty() {
        "Iasis"
    } else {
        &hub.name
    }
}

/// A hub's name, with enough of its serial to tell hubs of one name apart.
pub fn hub_title(state: &State, hub: &HubView) -> String {
    let name = display_name(hub);
    let matches: Vec<&HubView> = state
        .hubs
        .iter()
        .filter(|other| display_name(other).to_lowercase() == name.to_lowercase())
        .collect();
    if matches.len() < 2 {
        return name.to_owned();
    }
    let suffix = &hub.serial[hub.serial.len().saturating_sub(4)..];
    let unique = !matches
        .iter()
        .any(|other| other.serial != hub.serial && other.serial.ends_with(suffix));
    format!("{name} · {}", if unique { suffix } else { &hub.serial })
}

pub fn hub_devices(state: &State) -> Vec<HubDevices> {
    state
        .hubs
        .iter()
        .map(|hub| {
            let title = hub_title(state, hub);
            let devices = hub
                .ports
                .iter()
                .map(|port| Device {
                    hub_title: title.clone(),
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
                    sharing_enabled: state
                        .sharing
                        .as_ref()
                        .is_some_and(|sharing| sharing.enabled),
                    needs: state
                        .missing
                        .iter()
                        .find(|missing| port.needs.as_ref() == Some(&missing.id))
                        .cloned(),
                })
                .collect();
            HubDevices {
                hub: hub.clone(),
                title,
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

/// What a selection allows. Every selected device must allow an action.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeviceActions {
    pub dfu: Option<Request>,
    pub restart: Option<Request>,
    pub advance_setup: Option<Request>,
    /// Also covers revive.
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
            if devices.iter().all(|device| device.port.restore) {
                actions.restore = Some(hubs.clone());
            }
            if devices.iter().all(|device| device.port.reboot) {
                actions.restart = Some(Request::Reboot { hubs });
            }
        }
        let entering: Vec<&Device> = devices
            .iter()
            .copied()
            .filter(|device| !matches!(device.port.mode, Some(AppleMode::Dfu | AppleMode::KisDfu)))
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
                .filter(|device| {
                    device
                        .port
                        .advance_setup
                        .as_ref()
                        .is_some_and(|left| !left.is_empty())
                })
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

/// The hub power warnings to read before restoring or reviving the selection. Each names its
/// hub when there's more than one.
pub fn power_warnings(state: &State, restore: &[Selection]) -> Vec<(Option<String>, String)> {
    state
        .hubs
        .iter()
        .filter(|hub| restore.iter().any(|selection| selection.hub == hub.serial))
        .filter_map(|hub| {
            let warning = hub.restore_power_warning.clone()?;
            Some((
                (state.hubs.len() > 1).then(|| hub_title(state, hub)),
                warning,
            ))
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
}

impl RestoreConfirmation {
    pub fn request(&self, latest: bool) -> Request {
        Request::Restore {
            ecids: self
                .planned
                .iter()
                .map(|planned| planned.ecid.clone())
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

    pub fn message(&self) -> &'static str {
        "This erases all data and can't be undone."
    }

    pub fn choices(&self) -> Vec<Choice> {
        if !self
            .planned
            .iter()
            .any(|planned| planned.offer.as_ref().and_then(newer).is_some())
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
pub fn short_name(name: &str) -> &str {
    name.split(" (").next().unwrap_or(name)
}

/// The latest signed release when the store holds an older one.
pub fn newer(offer: &Offer) -> Option<&Release> {
    let (held, latest) = (offer.held.as_ref()?, offer.latest.as_ref()?);
    let older = match numeric_cmp(&held.version, &latest.version) {
        Ordering::Equal => numeric_cmp(&held.build, &latest.build) == Ordering::Less,
        order => order == Ordering::Less,
    };
    older.then_some(latest)
}

/// Compares digit runs by value, as Finder sorts names.
fn numeric_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |chars: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut digits = String::new();
                    while let Some(digit) = chars.next_if(char::is_ascii_digit) {
                        digits.push(digit);
                    }
                    digits.trim_start_matches('0').to_owned()
                };
                let (x, y) = (take(&mut a), take(&mut b));
                let order = x.len().cmp(&y.len()).then_with(|| x.cmp(&y));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
                a.next();
                b.next();
            }
        }
    }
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
        if power.source == PowerSource::Pd {
            ""
        } else {
            "USB "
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

pub fn in_progress(run: &OperationRun) -> bool {
    run.steps
        .iter()
        .any(|step| matches!(step.state, StepState::Active | StepState::Pending))
}

pub fn run_activity(run: &OperationRun) -> Option<String> {
    if run
        .steps
        .iter()
        .any(|step| matches!(step.erase, Some(EraseVerdict::Failed { .. })))
    {
        return Some("Erase Failed".into());
    }
    if let Some(active) = run
        .steps
        .iter()
        .find(|step| step.state == StepState::Active)
    {
        if let Some(progress) = active_restore_progress(active) {
            return Some(format!(
                "{} {}%",
                kind_active_title(active.kind),
                progress.percent
            ));
        }
        return Some(if is_active_restore(active) {
            format!("Preparing to {}", kind_title(active.kind))
        } else {
            kind_active_title(active.kind).into()
        });
    }
    let problem = run.steps.iter().find(|step| {
        matches!(
            step.state,
            StepState::Failed | StepState::NotStarted | StepState::Unconfirmed
        )
    });
    let pending = || {
        run.steps
            .iter()
            .find(|step| step.state == StepState::Pending)
    };
    problem.or_else(pending).map(state_title)
}

pub fn run_mark(run: &OperationRun, waiting_for_image: bool) -> Mark {
    if !waiting_for_image && let Some(progress) = run.steps.iter().find_map(active_restore_progress)
    {
        return Mark::Progress(Some(f64::from(progress.percent) / 100.0));
    }
    if in_progress(run) {
        return Mark::Progress(None);
    }
    if run.steps.iter().any(|step| {
        matches!(step.state, StepState::Failed | StepState::NotStarted)
            || matches!(step.erase, Some(EraseVerdict::Failed { .. }))
    }) {
        return Mark::Failed;
    }
    if run
        .steps
        .iter()
        .any(|step| step.state == StepState::Unconfirmed)
    {
        return Mark::Unconfirmed;
    }
    Mark::None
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
    match step.state {
        StepState::Pending => format!("{kind} Pending"),
        StepState::Active => kind_active_title(step.kind).into(),
        StepState::Complete => kind_completed_title(step.kind).into(),
        StepState::OnDevice => "Continue on Device".into(),
        StepState::NotStarted => format!("{kind} Did Not Start"),
        StepState::Failed => format!("{kind} Failed"),
        StepState::Unconfirmed => format!("{kind} Unconfirmed"),
        StepState::Skipped => format!("{kind} Skipped"),
    }
}

pub fn is_active_restore(step: &OperationStep) -> bool {
    step.state == StepState::Active && matches!(step.kind, StepKind::Restore | StepKind::Revive)
}

pub fn active_restore_progress(step: &OperationStep) -> Option<&Progress> {
    step.progress.as_ref().filter(|_| is_active_restore(step))
}

/// A restore phase as a caption: "Sending filesystem".
pub fn activity_caption(progress: &Progress) -> Option<String> {
    let mut chars = progress.name.chars();
    let first = chars.next()?;
    Some(
        first
            .to_uppercase()
            .chain(chars.as_str().to_lowercase().chars())
            .collect(),
    )
}

pub fn kind_title(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Restore => "Restore",
        StepKind::Revive => "Revive",
        StepKind::SetRegion => "Set Region",
        StepKind::Activate => "Activate",
        StepKind::RequestEnrollment => "Request Enrollment",
    }
}

fn kind_active_title(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Restore => "Restoring",
        StepKind::Revive => "Reviving",
        StepKind::SetRegion => "Setting Language and Region",
        StepKind::Activate => "Activating",
        StepKind::RequestEnrollment => "Requesting Enrollment",
    }
}

fn kind_completed_title(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Restore => "Restore Complete",
        StepKind::Revive => "Revive Complete",
        StepKind::SetRegion => "Language and Region Set",
        StepKind::Activate => "Activated",
        StepKind::RequestEnrollment => "Enrollment Requested",
    }
}

pub fn erase_title(erase: &EraseVerdict) -> String {
    match erase {
        EraseVerdict::Confirmed { .. } => "Erase Confirmed".into(),
        EraseVerdict::Failed { evidence } if evidence.is_empty() => "Erase Failed".into(),
        EraseVerdict::Failed { evidence } => format!("Erase Failed: {evidence}"),
        EraseVerdict::Unconfirmed => "No Erase Checkpoint Reported".into(),
    }
}

/// When each restore or revive under way among the devices should finish, if known.
pub fn restore_finishes<'a>(
    devices: impl IntoIterator<Item = &'a Device>,
) -> Vec<Option<DateTime<Utc>>> {
    devices
        .into_iter()
        .filter_map(|device| device.port.restore_finish())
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

/// The window subtitle while restores run, such as `3 restores · About 14 min remaining`.
pub fn restores_subtitle(count: usize, minutes: Option<i64>) -> String {
    let restores = if count == 1 {
        "1 restore".to_owned()
    } else {
        format!("{count} restores")
    };
    match (count, minutes) {
        (0, _) => String::new(),
        (_, None) => format!("{restores} in progress"),
        (_, Some(minutes)) => format!("{restores} · {}", time_remaining(minutes)),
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

fn completed_installation(job: &JobRecord) -> Option<&OperationStep> {
    job.run.steps.first().filter(|step| {
        step.state == StepState::Complete
            && matches!(step.kind, StepKind::Restore | StepKind::Revive)
    })
}

pub fn job_result(job: &JobRecord) -> String {
    if let Some(install) = completed_installation(job) {
        return if install.kind == StepKind::Restore {
            "Restored".into()
        } else {
            "Revived".into()
        };
    }
    run_activity(&job.run)
        .or_else(|| {
            job.run
                .steps
                .iter()
                .rev()
                .find(|step| step.state != StepState::Skipped)
                .or_else(|| job.run.steps.first())
                .map(state_title)
        })
        .unwrap_or_else(|| "—".into())
}

pub fn job_follow_up(job: &JobRecord) -> Option<String> {
    let install = completed_installation(job)?;
    if let Some(activity) = run_activity(&job.run) {
        return Some(activity);
    }
    if let Some(handoff) = job
        .run
        .steps
        .iter()
        .find(|step| step.state == StepState::OnDevice)
    {
        return Some(state_title(handoff));
    }
    matches!(install.erase, Some(EraseVerdict::Unconfirmed))
        .then(|| erase_title(&EraseVerdict::Unconfirmed))
}

/// The tray icon's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayStatus {
    Offline,
    Ready,
    Busy,
    Fault,
}

impl TrayStatus {
    pub fn new(state: Option<&State>) -> Self {
        let Some(state) = state.filter(|state| !state.hubs.is_empty()) else {
            return Self::Offline;
        };
        let ports = || state.hubs.iter().flat_map(|hub| &hub.ports);
        if state.hubs.iter().any(|hub| hub.notice.is_some())
            || ports().any(|port| port.light.hue == iasis_api::Hue::Red)
        {
            Self::Fault
        } else if state.images.fetch.is_some()
            || ports().any(|port| port.light.pulse || port.run.as_ref().is_some_and(in_progress))
        {
            Self::Busy
        } else {
            Self::Ready
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Offline => "Iasis, no hub connected",
            Self::Ready => "Iasis, ready",
            Self::Busy => "Iasis, busy",
            Self::Fault => "Iasis, needs attention",
        }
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

pub fn kind_icon(name: &str) -> &'static str {
    const KINDS: [(&str, &str); 12] = [
        ("ipad", "computer-apple-ipad-symbolic"),
        ("iphone", "phone-apple-iphone-symbolic"),
        ("ipod", "multimedia-player-apple-ipod-touch-symbolic"),
        ("macbook", "computer-symbolic"),
        ("mac", "computer-symbolic"),
        ("imac", "computer-symbolic"),
        ("homepod", "audio-speakers-symbolic"),
        ("audioaccessory", "audio-speakers-symbolic"),
        ("apple tv", "tv-symbolic"),
        ("appletv", "tv-symbolic"),
        ("apple watch", "preferences-system-time-symbolic"),
        ("watch", "preferences-system-time-symbolic"),
    ];
    let name = name.to_lowercase();
    KINDS
        .iter()
        .find(|(prefix, _)| name.starts_with(prefix))
        .map_or(UNKNOWN_ICON, |(_, icon)| icon)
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
    use iasis_api::{EraseVerdict, Job, OperationStep};

    use super::*;
    use crate::fixtures;

    fn actions(devices: &[Device]) -> DeviceActions {
        DeviceActions::new(devices)
    }

    fn step(kind: StepKind, state: StepState) -> OperationStep {
        OperationStep {
            kind,
            state,
            erase: None,
            system: None,
            language: None,
            progress: None,
            estimated_completion_at: None,
            error: None,
        }
    }

    fn target(port: u8, generation: u32, ecid: u64) -> Target {
        Target {
            port: Port::try_from(port).unwrap(),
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
                port: 3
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
        assert_eq!(name(&state, 4), "Unknown Device");
        state.hubs[0].ports[0].occupied = true;
        state.hubs[0].ports[0].hint = Some(Hint::Identifying);
        assert_eq!(name(&state, 1), "Identifying…");
        state.hubs[0].ports[1].enabled = false;
        assert_eq!(name(&state, 2), "Off");
    }

    #[test]
    fn a_peripheral_is_not_apple_but_a_named_device_with_no_usb_answer_is() {
        let mut state = fixtures::state();
        let port = &mut state.hubs[0].ports[0];
        port.occupied = true;
        port.device = Some("USB JTAG/serial debug unit".into());
        assert!(!devices(&state)[0].is_apple());
        // Without USB, the agent only names Apple devices.
        state.hubs[0].ports[0].usb = Some(Usb::Absent);
        assert!(devices(&state)[0].is_apple());
    }

    #[test]
    fn a_device_the_agent_holds_keeps_its_row_while_its_port_is_unoccupied() {
        let mut state = fixtures::state();
        let port = &mut state.hubs[0].ports[3];
        port.device = Some("MacBook Neo".into());
        port.hint = Some(Hint::Restarting);
        port.occupied = false;
        let restarting = devices(&state)[3].clone();
        assert_eq!(restarting.name(), "MacBook Neo");
        assert!(restarting.is_present() && restarting.appears_in_status_menu());
        assert_eq!(actions(&[restarting]), DeviceActions::default());

        let mut state = fixtures::state();
        state.hubs[0].ports[2].occupied = false;
        state.hubs[0].ports[2].job = None;
        let restoring = devices(&state)[2].clone();
        assert!(restoring.is_present());
        assert_eq!(restoring.mark(), Mark::Progress(Some(0.43)));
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
    fn power_readings_mark_a_usb_allowance_and_scale_their_units() {
        for (source, millivolts, milliamps, expected) in [
            (PowerSource::Usb, 5000, 900, "USB 5 V 900 mA (4.5 W)"),
            (PowerSource::Pd, 20000, 780, "20 V 780 mA (15.6 W)"),
            (PowerSource::Pd, 20000, 2250, "20 V 2.25 A (45 W)"),
            (PowerSource::Pd, 20000, 0, "20 V 0 A (0 W)"),
        ] {
            let power = PortPower {
                source,
                millivolts,
                milliamps,
            };
            assert_eq!(power_reading(&power), expected);
        }
    }

    #[test]
    fn the_note_is_a_fault_then_a_hint_then_the_mode() {
        let mut state = fixtures::state();
        let note = |state: &State, port: usize| devices(state)[port - 1].note();
        let text = |note: Option<Note>| note.map(|note| note.text);
        assert_eq!(text(note(&state, 2)).as_deref(), Some("DFU"));
        // A restore under way needs no mode note.
        assert_eq!(note(&state, 3), None);

        state.hubs[0].ports[1].hint = Some(Hint::Identifying);
        assert_eq!(note(&state, 2), None);
        state.hubs[0].ports[1].hint = Some(Hint::Restarting);
        assert_eq!(text(note(&state, 2)).as_deref(), Some("Restarting"));
        state.hubs[0].ports[1].hint = None;
        state.hubs[0].ports[1].mode = Some(AppleMode::Booted);
        assert_eq!(note(&state, 2), None);

        let fault = note(&state, 5).unwrap();
        assert!(fault.alert);
        state.hubs[0].ports[4].enabled = false;
        state.hubs[0].ports[4].hint = Some(Hint::Restarting);
        assert_eq!(note(&state, 5), Some(fault));
    }

    #[test]
    fn a_row_is_marked_by_its_operation_outcome() {
        let mut state = fixtures::state();
        let mark = |state: &State, port: usize| devices(state)[port - 1].mark();
        assert_eq!(mark(&state, 1), Mark::None);
        assert_eq!(mark(&state, 3), Mark::Progress(Some(0.43)));
        assert_eq!(mark(&state, 4), Mark::None);
        state.hubs[0].ports[3].run.as_mut().unwrap().steps[0].state = StepState::Failed;
        assert_eq!(mark(&state, 4), Mark::Failed);
        state.hubs[0].ports[3].run.as_mut().unwrap().steps[0].state = StepState::Unconfirmed;
        assert_eq!(mark(&state, 4), Mark::Unconfirmed);

        // With no run, the job's phase marks the row.
        state.hubs[0].ports[3].run = None;
        assert_eq!(mark(&state, 4), Mark::None);
        state.hubs[0].ports[3].job = Some(Job {
            operation: Operation::Revive,
            phase: RestorePhase::Running,
        });
        assert_eq!(mark(&state, 4), Mark::Progress(None));
        assert!(devices(&state)[3].activity().is_some());
    }

    #[test]
    fn only_an_active_restore_reports_its_percent() {
        let state = fixtures::state();
        let mut run = devices(&state)[2].port.run.clone().unwrap();
        assert_eq!(
            active_restore_progress(&run.steps[0]).map(|progress| progress.percent),
            Some(43)
        );
        assert!(
            devices(&state)[2]
                .activity()
                .is_some_and(|activity| activity.contains("43%"))
        );
        assert_eq!(
            activity_caption(active_restore_progress(&run.steps[0]).unwrap()).as_deref(),
            Some("Sending filesystem")
        );
        for finished in [StepState::Failed, StepState::Complete] {
            run.steps[0].state = finished;
            assert!(active_restore_progress(&run.steps[0]).is_none());
        }
    }

    #[test]
    fn a_run_is_marked_and_described_by_its_steps() {
        use StepKind::*;
        use StepState::*;
        let with_erase = |erase| OperationStep {
            erase: Some(erase),
            ..step(Restore, Complete)
        };
        let cases = [
            (
                "preparing",
                vec![step(Restore, Active)],
                Mark::Progress(None),
                Some("Restore"),
            ),
            (
                "not started",
                vec![step(Restore, NotStarted)],
                Mark::Failed,
                Some("Restore"),
            ),
            (
                "a later step running",
                vec![step(Restore, Complete), step(SetRegion, Active)],
                Mark::Progress(None),
                Some("Region"),
            ),
            (
                "a later step failed",
                vec![
                    step(Restore, Complete),
                    step(SetRegion, Failed),
                    step(Activate, Skipped),
                ],
                Mark::Failed,
                Some("Region"),
            ),
            (
                "a later step unconfirmed",
                vec![
                    step(Restore, Complete),
                    step(RequestEnrollment, Unconfirmed),
                ],
                Mark::Unconfirmed,
                Some("Enrollment"),
            ),
            (
                "erase failed",
                vec![with_erase(EraseVerdict::Failed {
                    evidence: "Failed".into(),
                })],
                Mark::Failed,
                Some("Erase"),
            ),
            (
                "erase unconfirmed",
                vec![with_erase(EraseVerdict::Unconfirmed)],
                Mark::None,
                None,
            ),
            (
                "handed to the device",
                vec![step(SetRegion, Complete), step(RequestEnrollment, OnDevice)],
                Mark::None,
                None,
            ),
            (
                "everything skipped",
                vec![step(SetRegion, Skipped), step(Activate, Skipped)],
                Mark::None,
                None,
            ),
            (
                "everything complete",
                vec![step(Restore, Complete), step(SetRegion, Complete)],
                Mark::None,
                None,
            ),
        ];
        for (name, steps, mark, activity) in cases {
            let run = OperationRun { ecid: None, steps };
            assert_eq!(run_mark(&run, false), mark, "{name}");
            match (run_activity(&run), activity) {
                (Some(shown), Some(fragment)) => {
                    assert!(shown.contains(fragment), "{name}: {shown}")
                }
                (shown, None) => assert_eq!(shown, None, "{name}"),
                (None, Some(_)) => panic!("{name}: no activity"),
            }
        }
    }

    #[test]
    fn a_hand_off_to_the_device_passes_on_the_devices_message() {
        let mut state = fixtures::state();
        let mut handoff = step(StepKind::RequestEnrollment, StepState::OnDevice);
        handoff.error = Some("Sign in to continue enrollment.".into());
        state.hubs[0].ports[3].run = Some(OperationRun {
            ecid: None,
            steps: vec![step(StepKind::SetRegion, StepState::Complete), handoff],
        });
        state.hubs[0].ports[3].hint = Some(Hint::ContinueOnDevice);
        let note = devices(&state)[3].note().unwrap();
        assert_eq!(
            note.detail.as_deref(),
            Some("Sign in to continue enrollment.")
        );
    }

    #[test]
    fn a_device_waiting_for_the_downloading_image_shows_no_percent() {
        let mut state = fixtures::state();
        state.hubs[0].ports[2].awaiting = state.images.fetch.as_ref().map(|fetch| fetch.id.clone());
        assert_eq!(devices(&state)[2].mark(), Mark::Progress(None));
    }

    #[test]
    fn the_estimate_is_the_last_finish_while_every_active_restore_has_one() {
        let mut state = fixtures::state();
        let remaining =
            |state: &State, now| minutes_remaining(restore_finishes(&devices(state)), now);
        // The iPad's restore is due at 1000 s and a Mac's revive at 1090 s.
        state.hubs[0].ports[2].run.as_mut().unwrap().steps[0].estimated_completion_at =
            Some(at(1000));
        let restore = &mut state.hubs[0].ports[3].run.as_mut().unwrap().steps[0];
        restore.kind = StepKind::Revive;
        restore.state = StepState::Active;
        restore.estimated_completion_at = Some(at(1090));
        assert_eq!(remaining(&state, at(935)), Some(3));
        assert_eq!(remaining(&state, at(999)), Some(2));
        assert_eq!(remaining(&state, at(1000)), None);

        // A restore with no estimate, or waiting for its image, makes the whole estimate unknown.
        for phase in [RestorePhase::Preparing, RestorePhase::Running] {
            state.hubs[0].ports[1].job = Some(Job {
                operation: Operation::Restore,
                phase,
            });
            assert!(remaining(&state, at(935)).is_none());
        }
        state.hubs[0].ports[1].job = None;
        state.hubs[0].ports[2].awaiting = Some("image".into());
        assert!(remaining(&state, at(935)).is_none());
        state.hubs[0].ports[2].awaiting = None;
        state.hubs[0].ports[3].run.as_mut().unwrap().steps[0].estimated_completion_at = None;
        assert!(remaining(&state, at(935)).is_none());

        // A finished restore leaves the estimate. Under a minute reads as zero.
        let revive = &mut state.hubs[0].ports[3].run.as_mut().unwrap().steps[0];
        revive.estimated_completion_at = Some(at(1090));
        let steps = &mut state.hubs[0].ports[2].run.as_mut().unwrap().steps;
        steps[0].state = StepState::Complete;
        steps[1].state = StepState::Active;
        assert_eq!(remaining(&state, at(1030)), Some(1));
        assert_eq!(remaining(&state, at(1031)), Some(0));
        assert_eq!(remaining(&state, at(1090)), None);
        state.hubs[0].ports[3].run.as_mut().unwrap().steps[0].state = StepState::Failed;
        assert!(remaining(&state, at(935)).is_none());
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

        let chosen: Vec<Device> = devices(&state)
            .into_iter()
            .filter(|device| [2, 4].contains(&device.port.number))
            .collect();
        let targets = vec![
            target(2, 2, 0x0010_0000_a515_0007),
            target(4, 4, 0x0002_0000_a515_0009),
        ];
        assert_eq!(
            actions(&chosen).restore,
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
        let pick = |state: &State, ports: [u8; 2]| -> Vec<Device> {
            devices(state)
                .into_iter()
                .filter(|device| ports.contains(&device.port.number))
                .collect()
        };
        assert!(actions(&pick(&state, [3, 4])).restore.is_none());
        state.hubs[1].session = None;
        assert!(actions(&pick(&state, [2, 4])).restore.is_none());
    }

    #[test]
    fn a_restore_offers_the_latest_release_only_when_the_store_holds_an_older_one() {
        let release = |version: &str, build: &str| Release {
            os: "macOS".into(),
            version: version.into(),
            build: build.into(),
            bytes: 25_600_000_000,
        };
        let (newest, older) = (release("27.2.1", "26B131"), release("26.6", "25G80"));
        let offer = |latest: &Release, held: &Release| Offer {
            latest: Some(latest.clone()),
            held: Some(held.clone()),
            problem: None,
        };
        let planned = |port: u8, ecid: &str, offer: Offer| Planned {
            ecid: ecid.into(),
            hub: "a0000000a5150010".into(),
            port,
            device: None,
            offer: Some(offer),
        };
        let mut plan = vec![
            planned(2, "00100000a5150007", offer(&newest, &newest)),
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
        };
        let latest_flags = |planned: &[Planned]| -> Vec<bool> {
            confirm(planned)
                .choices()
                .iter()
                .map(|choice| choice.latest)
                .collect()
        };
        assert_eq!(latest_flags(&plan), [false]);

        plan[0].offer = Some(offer(&newest, &older));
        assert_eq!(latest_flags(&plan), [true, false]);
        plan[0].offer = Some(Offer {
            problem: Some("no route".into()),
            ..Offer::default()
        });
        assert_eq!(latest_flags(&plan), [false]);

        // The build breaks a tie between equal versions, numerically.
        assert!(
            newer(&offer(
                &release("27.2.1", "26B131"),
                &release("27.2.1", "26B99")
            ))
            .is_some()
        );
        assert!(newer(&offer(&older, &newest)).is_none());

        assert_eq!(
            confirm(&plan).request(true),
            Request::Restore {
                ecids: vec!["00100000a5150007".into(), "00020000a5150009".into()],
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
                ecids: vec!["00100000a5150007".into()],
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
        assert!(all.dfu.is_none() && all.restart.is_none() && all.restore.is_none());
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
        assert!(offered.restore.is_none() && offered.advance_setup.is_none());
        assert_eq!(
            offered.dfu,
            Some(Request::Dfu {
                hubs: selections(&[&devices(&state)[3]]).unwrap()
            })
        );
        state.hubs[0].ports[3].dfu = false;
        for mode in [AppleMode::Dfu, AppleMode::PortDfu, AppleMode::Kis] {
            state.hubs[0].ports[3].mode = Some(mode);
            assert!(actions(&chosen(&state)).dfu.is_none());
        }
        state.hubs[0].ports[3].dfu = true;
        state.hubs[0].ports[1].mode = Some(AppleMode::PortDfu);
        assert!(actions(&chosen(&state)).dfu.is_none());
    }

    #[test]
    fn advance_setup_leaves_out_devices_with_nothing_left_to_set_up() {
        let mut state = fixtures::state();
        let offered = |state: &State, ports: &[u8]| -> Vec<u8> {
            let chosen: Vec<Device> = devices(state)
                .into_iter()
                .filter(|device| ports.contains(&device.port.number))
                .collect();
            match actions(&chosen).advance_setup {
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
        state.hubs[0].ports[1].advance_setup = Some(vec![StepKind::RequestEnrollment]);
        state.hubs[0].ports[3].advance_setup = Some(Vec::new());
        assert_eq!(offered(&state, &[2, 4]), [2]);
        assert!(offered(&state, &[4]).is_empty());

        // A device that can't take Advance Setup withholds it.
        state.hubs[0].ports[3].advance_setup = None;
        assert!(offered(&state, &[2, 4]).is_empty());
    }

    #[test]
    fn hubs_with_one_name_are_told_apart_by_their_serials() {
        let mut state = fixtures::state();
        assert_eq!(hub_devices(&state)[0].title, "Repair Bench");
        let mut other = state.hubs[0].clone();
        other.serial = "80000000a515000f".into();
        other.name = other.name.to_uppercase();
        state.hubs.push(other);
        let titles: Vec<String> = hub_devices(&state)
            .into_iter()
            .map(|hub| hub.title)
            .collect();
        assert!(titles[0].starts_with("Repair Bench") && titles[0].ends_with("0010"));
        assert!(titles[1].starts_with("REPAIR BENCH") && titles[1].ends_with("000f"));
    }

    #[test]
    fn a_power_warning_names_its_hub_only_among_several() {
        let mut state = fixtures::state();
        state.hubs[0].restore_power_warning = Some("Connect a power supply.".into());
        let mut cart = state.hubs[0].clone();
        cart.serial = "80000000a515000f".into();
        cart.name = "Cart".into();
        cart.restore_power_warning = Some("Use a larger power supply.".into());
        let mut spare = cart.clone();
        spare.serial = "spare".into();
        spare.name = "Spare".into();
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
                (
                    Some("Repair Bench".into()),
                    "Connect a power supply.".into()
                ),
                (Some("Cart".into()), "Use a larger power supply.".into()),
            ]
        );
        state.hubs.truncate(1);
        assert_eq!(
            power_warnings(&state, &[selection("a0000000a5150010")]),
            [(None, "Connect a power supply.".into())]
        );
        state.hubs[0].restore_power_warning = None;
        assert_eq!(power_warnings(&state, &[selection("a0000000a5150010")]), []);
    }

    #[test]
    fn a_completed_install_is_the_result_and_a_later_problem_the_follow_up() {
        let state: State =
            serde_json::from_str(include_str!("../../../crates/api/fixtures/state.json")).unwrap();
        let mut job = state.jobs[0].clone();
        assert_eq!(job_result(&job), "Restored");
        assert!(job_follow_up(&job).is_some_and(|problem| problem.contains("Region")));
        job.run.steps.truncate(1);
        assert_eq!(job_follow_up(&job), None);
        job.run.steps[0].erase = Some(EraseVerdict::Failed {
            evidence: String::new(),
        });
        assert_eq!(job_result(&job), "Restored");
        assert!(job_follow_up(&job).is_some_and(|problem| problem.contains("Erase")));
        job.run.steps[0].erase = Some(EraseVerdict::Unconfirmed);
        assert!(job_follow_up(&job).is_some());
        assert_eq!(job_follow_up(&state.jobs[1]), None);
    }

    #[test]
    fn the_tray_follows_connected_hubs_and_port_lights() {
        let mut state = fixtures::state();
        assert_eq!(TrayStatus::new(None), TrayStatus::Offline);
        assert_eq!(TrayStatus::new(Some(&state)), TrayStatus::Fault);
        state.hubs[0]
            .ports
            .retain(|port| port.light.hue != iasis_api::Hue::Red);
        let fetch = state.images.fetch.take();
        assert_eq!(TrayStatus::new(Some(&state)), TrayStatus::Busy);
        state.hubs[0].ports.retain(|port| !port.light.pulse);
        assert_eq!(TrayStatus::new(Some(&state)), TrayStatus::Ready);
        state.hubs[0].ports[0].run = Some(OperationRun {
            ecid: None,
            steps: vec![step(StepKind::SetRegion, StepState::Active)],
        });
        assert_eq!(TrayStatus::new(Some(&state)), TrayStatus::Busy);
        state.hubs[0].ports[0].run.as_mut().unwrap().steps[0].state = StepState::Complete;
        assert_eq!(TrayStatus::new(Some(&state)), TrayStatus::Ready);
        state.images.fetch = fetch;
        assert_eq!(TrayStatus::new(Some(&state)), TrayStatus::Busy);
        state.hubs[0].notice = Some("Cannot read hub".into());
        assert_eq!(TrayStatus::new(Some(&state)), TrayStatus::Fault);
        state.hubs.clear();
        assert_eq!(TrayStatus::new(Some(&state)), TrayStatus::Offline);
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
