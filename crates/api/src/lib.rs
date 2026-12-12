//! JSON messages for the local agent socket. File uploads append raw bytes after the request
//! line.

use chrono::{DateTime, Utc};
pub use iasis_protocol::{AppleMode, Hue, Light, Port, RestorePhase, Status};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    State,
    /// Stream state changes until the client disconnects.
    Watch,
    /// Identify the selected devices for restore confirmation. This may enter DFU or recovery.
    Plan {
        hubs: Vec<Selection>,
    },
    /// Erase the selected devices. The client must confirm the selection first. Set `latest`
    /// to prefer a new download over an older signed image. `options` overrides the restore
    /// settings for this request only.
    Restore {
        ecids: Vec<String>,
        latest: bool,
        #[serde(default, skip_serializing_if = "RestoreOptions::is_empty")]
        options: RestoreOptions,
    },
    /// Repair the system and preserve user data.
    Revive {
        hubs: Vec<Selection>,
        latest: bool,
    },
    /// Validate the whole selection before signalling DFU on any port.
    Dfu {
        hubs: Vec<Selection>,
    },
    Reboot {
        hubs: Vec<Selection>,
    },
    /// `setup` overrides the restore settings' setup choices for this request only.
    AdvanceSetup {
        hubs: Vec<Selection>,
        #[serde(default, skip_serializing_if = "SetupChoices::is_empty")]
        setup: SetupChoices,
    },
    Power {
        hub: String,
        port: u8,
        on: bool,
    },
    /// Map Apple Debug USB to the primary USB 2 pair when enabled.
    DebugUsb {
        hub: String,
        port: u8,
        on: bool,
    },
    Rename {
        hub: String,
        name: String,
    },
    Brightness {
        hub: String,
        percent: u8,
    },
    /// Flash the bundled image, or the UF2 payload when `bytes` is set.
    Update {
        hub: String,
        bytes: Option<u64>,
    },
    Sharing {
        enabled: bool,
    },
    /// Change the restore settings `options` names and keep the rest.
    RestoreSettings(RestoreOptions),
    /// Generate an identity when the agent has none.
    CreateSupervision,
    /// Replace the identity with a password-protected, base64-encoded PKCS #12 archive.
    ImportSupervision {
        pkcs12: String,
        password: String,
    },
    /// Export the certificate and private key in an encrypted PKCS #12 archive.
    ExportSupervision {
        password: String,
    },
    /// Download a signed build, defaulting to the newest for the model.
    Download {
        model: String,
        build: Option<String>,
    },
    /// List signed releases, newest first.
    Releases {
        model: String,
    },
    /// Read the IPSW from the binary payload and verify it before import.
    Import {
        name: String,
        bytes: u64,
    },
    /// Cancel an unfinished download or remove the stored archive.
    Remove {
        image: String,
    },
    Catalog,
    Diagnostics {
        hub: String,
    },
    /// Current hub state and recent host and firmware events as plain text.
    Report,
}

impl Request {
    pub fn payload(&self) -> u64 {
        match self {
            Self::Import { bytes, .. }
            | Self::Update {
                bytes: Some(bytes), ..
            } => *bytes,
            _ => 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Ok,
    Error(String),
    State(Box<State>),
    Catalog(Vec<CatalogModel>),
    Releases(Vec<Release>),
    Plan(Vec<Planned>),
    Jobs(Vec<u64>),
    /// The supervision identity as a PKCS #12 archive, in base64.
    Supervision(String),
    Diagnostics(Box<Diagnostics>),
    /// The report's text, which can be more than 10 MB.
    Report(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub hub: String,
    pub session: u32,
    pub targets: Vec<Target>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub port: Port,
    pub generation: u32,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "ecid")]
    pub ecid: Option<u64>,
}

/// ECIDs use 16 hexadecimal digits on the wire.
mod ecid {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(id: &Option<u64>, serializer: S) -> Result<S::Ok, S::Error> {
        match id {
            Some(id) => serializer.serialize_str(&format!("{id:016x}")),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<u64>, D::Error> {
        Option::<String>::deserialize(deserializer)?
            .map(|text| {
                (text.len() == 16)
                    .then(|| u64::from_str_radix(&text, 16).ok())
                    .flatten()
                    .filter(|id| *id != 0)
                    .ok_or_else(|| D::Error::custom("expected a nonzero 16-digit hexadecimal ECID"))
            })
            .transpose()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Planned {
    pub ecid: String,
    pub hub: String,
    pub port: u8,
    /// The model's catalog name, such as `MacBook Air (13-inch, M5)`. Absent when the catalog
    /// doesn't list the model.
    pub device: Option<String>,
    /// Absent until the agent identifies the model.
    pub offer: Option<Offer>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    /// The newest release Apple signs for the device.
    pub latest: Option<Release>,
    /// Newest matching local image, excluding releases the catalog reports as unsigned.
    pub held: Option<Release>,
    /// Catalog error, if signing status is unavailable.
    pub problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub os: String,
    pub version: String,
    pub build: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogModel {
    pub identifier: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub version: String,
    pub hubs: Vec<HubView>,
    /// Serials of hubs being flashed, including while they are in the bootloader.
    pub updating_hubs: Vec<String>,
    #[serde(default)]
    pub jobs: Vec<JobRecord>,
    pub images: Images,
    /// Absent where the host can't share its internet connection over USB.
    pub sharing: Option<Sharing>,
    pub restore_settings: RestoreSettings,
    pub supervision: Supervision,
    pub missing: Vec<Prerequisite>,
}

/// One operation retained by the running agent, including after its device disconnects.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobRecord {
    pub id: u64,
    pub hub: String,
    pub port: Port,
    /// Display name and hardware serial of the device identified by this run.
    pub device: Option<String>,
    pub serial: Option<String>,
    pub run: OperationRun,
}

/// Host defaults for restore and setup.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestoreSettings {
    pub shutdown_macs: bool,
    /// Advance iPhone and iPad setup with `setup` after each erase.
    pub advance_setup: bool,
    /// Also used by Advance Setup.
    pub setup: SetupOptions,
}

/// A patch to the host defaults or an override for one restore.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestoreOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shutdown_macs: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advance_setup: Option<bool>,
    #[serde(default, skip_serializing_if = "SetupChoices::is_empty")]
    pub setup: SetupChoices,
}

impl RestoreOptions {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Setup choices to change or override. Fields left out keep the restore settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupChoices {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enroll: Option<bool>,
}

impl SetupChoices {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupOptions {
    #[serde(flatten)]
    pub region: SetupLanguage,
    #[serde(default)]
    pub enroll: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupLanguage {
    /// A device language such as `en-AU`.
    pub language: String,
    /// A regional format such as `en_AU`.
    pub locale: String,
}

/// US English, for a host whose own language and region are unknown.
impl Default for SetupLanguage {
    fn default() -> Self {
        Self {
            language: "en-US".into(),
            locale: "en_US".into(),
        }
    }
}

/// Missing host dependency or service needed by a device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prerequisite {
    pub id: String,
    pub name: String,
    /// Download URL, if installation is required.
    pub url: Option<String>,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HubView {
    pub serial: String,
    /// Empty for an unnamed hub.
    pub name: String,
    pub session: Option<u32>,
    /// Empty when the agent cannot read the firmware version.
    pub firmware: String,
    /// Bundled update, present when it differs from the installed firmware.
    pub update: Option<FirmwareUpdate>,
    /// The negotiated rate between the host and the hub.
    pub upstream_mbps: Option<u16>,
    pub supply: Supply,
    /// Warning to show before restoring devices that share a host current limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restore_power_warning: Option<String>,
    pub pool: Option<Pool>,
    /// Whether a host holds the firmware session.
    pub host: bool,
    /// Whether the host accepts restore requests from the hub button.
    pub restores: bool,
    pub brightness: u8,
    pub ports: Vec<PortView>,
    /// Hub access error, the last button restore error or why the hub needs a power supply.
    pub notice: Option<String>,
}

impl HubView {
    pub fn unreadable(serial: String, notice: String) -> Self {
        Self {
            serial,
            name: String::new(),
            session: None,
            firmware: String::new(),
            update: None,
            upstream_mbps: None,
            supply: Supply::Off,
            restore_power_warning: None,
            pool: None,
            host: false,
            restores: false,
            brightness: 0,
            ports: Vec::new(),
            notice: Some(notice),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareUpdate {
    pub version: String,
    /// A protocol mismatch prevents access to ports until the firmware is updated.
    pub required: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Supply {
    Brick,
    Host,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pool {
    pub budget_mw: u32,
    pub allocated_mw: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PortView {
    pub number: u8,
    pub generation: u32,
    pub occupied: bool,
    /// Device identity persists through restarts initiated by Iasis.
    pub device: Option<String>,
    /// The model identifier, such as `Mac17,3`.
    pub model: Option<String>,
    /// Hardware serial reported in recovery, by a booted Mac, or by a paired iPhone or iPad.
    pub serial: Option<String>,
    /// Installed OS reported by a booted iPhone or iPad that trusts this host.
    pub system: Option<SystemVersion>,
    /// ECID as a 16-digit hex string.
    pub ecid: Option<String>,
    pub usb: Option<Usb>,
    /// Present only for an Apple USB device.
    pub mode: Option<AppleMode>,
    pub light: Light,
    /// What the port is doing, or the next step it needs.
    pub hint: Option<Hint>,
    pub link: Option<UsbLink>,
    /// The link's signalling rate in Mb/s, when the host enumerated the device on it.
    pub link_mbps: Option<u16>,
    pub power: Option<PortPower>,
    pub allocated_mw: u32,
    /// Fault text shared with the hub screen.
    pub fault: Option<String>,
    pub dfu: bool,
    /// Steps Advance Setup would run on an idle, booted iPhone or iPad with the restore
    /// settings, including any the agent couldn't check. Empty when none are left. `None` when
    /// the device can't take Advance Setup.
    pub advance_setup: Option<Vec<StepKind>>,
    pub reboot: bool,
    /// Enables both restore and revive.
    pub restore: bool,
    pub enabled: bool,
    pub job: Option<Job>,
    /// Image ID for a restore waiting on a download. Match it to [`Images::fetch`].
    pub awaiting: Option<String>,
    /// Steps for the current device, retained until it returns from restart or its failure
    /// can be inspected.
    pub run: Option<OperationRun>,
    /// ID of the host prerequisite blocking this restore.
    pub needs: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hint {
    Restarting,
    EnteringDfu,
    /// The hub sent DFU but the host has not observed entry.
    DfuNotConfirmed,
    WaitingForImage,
    ContinueOnDevice,
    WaitingForPower,
    /// USB data access needs approval on the device.
    Unlock,
    /// The Mac reports that this connector lacks DFU USB.
    NotDfuPort,
    Identifying,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Usb {
    Absent,
    InterfaceUnavailable,
    Other,
    /// Several devices share the path. The host cannot select one safely.
    Ambiguous,
    Apple,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsbLink {
    /// A link of unknown speed.
    Usb,
    Usb2,
    Usb3,
}

/// PD contract, or what the device can draw without one. Actual draw is unknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortPower {
    pub source: PowerSource,
    pub millivolts: u16,
    pub milliamps: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerSource {
    Pd,
    Usb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub operation: Operation,
    pub phase: RestorePhase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Restore,
    Revive,
}

impl std::fmt::Display for Operation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Restore => "restore",
            Self::Revive => "revive",
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub name: String,
    pub percent: u8,
}

impl PortView {
    /// When the port's restore or revive should finish. `Some(None)` means one is under way
    /// without an estimate.
    pub fn restore_finish(&self) -> Option<Option<DateTime<Utc>>> {
        if let Some(step) = self.run.as_ref().and_then(OperationRun::active_restore) {
            Some(
                step.estimated_completion_at
                    .filter(|_| self.awaiting.is_none()),
            )
        } else if self.run.is_none()
            && self.job.is_some_and(|job| {
                matches!(job.phase, RestorePhase::Preparing | RestorePhase::Running)
            })
        {
            Some(None)
        } else {
            None
        }
    }
}

/// Time remaining until the last selected restore or revive finishes.
pub fn selected_restore_remaining_secs<'a>(
    ports: impl IntoIterator<Item = &'a PortView>,
    now: DateTime<Utc>,
) -> Option<u32> {
    restore_remaining_secs(ports.into_iter().filter_map(PortView::restore_finish), now)
}

/// Returns `None` unless every active job has a future estimate.
pub fn restore_remaining_secs(
    estimates: impl IntoIterator<Item = Option<DateTime<Utc>>>,
    now: DateTime<Utc>,
) -> Option<u32> {
    let mut latest = None;
    for estimate in estimates {
        latest = latest.max(Some(estimate.filter(|at| *at > now)?));
    }
    (latest? - now).num_seconds().try_into().ok()
}

/// The steps requested together for one target, in execution order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationRun {
    pub ecid: Option<String>,
    pub steps: Vec<OperationStep>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationStep {
    pub kind: StepKind,
    pub state: StepState,
    /// The device's erase checkpoint, independent of the installation result.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub erase: Option<EraseVerdict>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<SystemVersion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<SetupLanguage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<Progress>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estimated_completion_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum EraseVerdict {
    Confirmed { evidence: String },
    Failed { evidence: String },
    Unconfirmed,
}

impl std::fmt::Display for EraseVerdict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Confirmed { .. } => f.write_str("Erase confirmed"),
            Self::Failed { evidence } => write!(f, "Erase failed: {evidence}"),
            Self::Unconfirmed => f.write_str("No erase checkpoint reported"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Restore,
    Revive,
    SetRegion,
    Activate,
    RequestEnrollment,
}

impl StepKind {
    /// The steps of Advance Setup. Enrollment is optional.
    pub const SETUP: [Self; 3] = [Self::SetRegion, Self::Activate, Self::RequestEnrollment];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Pending,
    NotStarted,
    Active,
    Complete,
    Failed,
    Unconfirmed,
    OnDevice,
    Skipped,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemVersion {
    pub os: String,
    pub version: String,
    pub build: String,
}

impl std::fmt::Display for StepKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Restore => "Restore",
            Self::Revive => "Revive",
            Self::SetRegion => "Set region",
            Self::Activate => "Activate",
            Self::RequestEnrollment => "Request enrollment",
        })
    }
}

impl std::fmt::Display for StepState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Pending => "pending",
            Self::NotStarted => "not started",
            Self::Active => "in progress",
            Self::Complete => "complete",
            Self::Failed => "failed",
            Self::Unconfirmed => "unconfirmed",
            Self::OnDevice => "continue on device",
            Self::Skipped => "skipped",
        })
    }
}

impl std::fmt::Display for OperationStep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.kind, self.state)?;
        if let Some(os) = &self.system {
            write!(f, " · {} {} ({})", os.os, os.version, os.build)?;
        }
        if let Some(region) = &self.language {
            write!(f, " · {} / {}", region.language, region.locale)?;
        }
        if let Some(reason) = &self.error {
            write!(f, " · {reason}")?;
        }
        if let Some(erase) = &self.erase {
            write!(f, " · {erase}")?;
        }
        Ok(())
    }
}

impl std::fmt::Display for OperationRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (i, step) in self.steps.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            write!(f, "{step}")?;
        }
        Ok(())
    }
}

impl OperationRun {
    pub fn device_ecid(&self) -> Option<u64> {
        u64::from_str_radix(self.ecid.as_deref()?, 16).ok()
    }

    pub fn active_restore(&self) -> Option<&OperationStep> {
        self.steps.iter().find(|step| {
            step.state == StepState::Active
                && matches!(step.kind, StepKind::Restore | StepKind::Revive)
        })
    }

    pub fn finished(&self) -> bool {
        self.steps
            .iter()
            .all(|step| !matches!(step.state, StepState::Pending | StepState::Active))
    }

    pub fn succeeded(&self) -> bool {
        self.steps.iter().all(|step| {
            matches!(step.state, StepState::Complete | StepState::Skipped)
                && !matches!(step.erase, Some(EraseVerdict::Failed { .. }))
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Images {
    pub images: Vec<Image>,
    pub fetch: Option<Fetch>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Image {
    pub id: String,
    pub os: String,
    pub version: String,
    pub build: String,
    pub bytes: u64,
    pub models: Vec<String>,
    pub ready: bool,
    pub error: Option<String>,
    pub path: Option<String>,
    /// Removal is deferred while a restore is reading the archive.
    pub in_use: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fetch {
    pub id: String,
    pub version: String,
    pub build: String,
    pub bytes: u64,
    pub done: u64,
    /// When the download should finish at its average rate so far.
    pub estimated_completion_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sharing {
    pub enabled: bool,
    /// The host can serve USB devices, even if no port is using it yet.
    pub ready: bool,
    pub problem: Option<String>,
    pub ports: Vec<SharingPort>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharingPort {
    pub hub: String,
    pub port: u8,
    /// The port's gateway is running.
    pub active: bool,
    pub problem: Option<String>,
}

/// Devices enrolled with this supervision certificate can pair without a Trust prompt.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Supervision {
    /// The certificate's common name.
    pub name: Option<String>,
    /// Base64-encoded DER certificate for the enrollment profile.
    pub certificate: Option<String>,
    pub problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Diagnostics {
    /// Raw IasisOS status follows the firmware's protocol version.
    pub status: Status,
    /// The hub's USB 2 hub function.
    pub hub: Topology,
    pub upstream_mbps: Option<u16>,
    pub ports: Vec<PortUsb>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortUsb {
    pub number: u8,
    pub usb2: Topology,
    pub superspeed: Companion,
    /// USB enumeration can be empty even with a device physically attached.
    pub devices: Vec<UsbDevice>,
    pub assessment: String,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub struct Topology {
    pub bus: String,
    pub port_chain: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Companion {
    Mapped {
        topology: Topology,
    },
    /// The host cannot identify the matching SuperSpeed hub.
    Unavailable,
    /// Conflicting paths prevent assigning a SuperSpeed device.
    Ambiguous,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speed {
    Unknown,
    Low,
    Full,
    High,
    Super,
    SuperPlus,
}

impl std::fmt::Display for Speed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unknown => "unknown speed",
            Self::Low => "Low Speed",
            Self::Full => "Full Speed",
            Self::High => "High Speed",
            Self::Super => "SuperSpeed",
            Self::SuperPlus => "SuperSpeed+",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsbDevice {
    pub topology: Topology,
    pub vendor_id: u16,
    pub product_id: u16,
    pub serial_number: Option<String>,
    pub product: Option<String>,
    pub speed: Speed,
    pub apple: Option<AppleUsb>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppleUsb {
    pub mode: AppleMode,
    pub model: Option<String>,
    pub ecid: Option<String>,
}

#[cfg(test)]
mod fixtures;
