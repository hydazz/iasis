//! JSON messages for the local agent socket. File uploads append raw bytes after the request
//! line.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
pub use iasis_protocol::{
    AppleMode, Hue, JobKind, Light, Port, PortPower, PowerAgreement, PowerPolicy, Setpoint, Status,
    StepKind,
};
use serde::{Deserialize, Serialize};

pub mod display;
pub use display::{HubDisplay, PortDisplay};

// Give native clients a stable discriminator without changing the compact USB encoding.
#[derive(Serialize, Deserialize)]
#[serde(
    remote = "PowerPolicy",
    tag = "mode",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum Policy {
    Automatic,
    Priority(#[serde(with = "watts")] u8),
    Limit(#[serde(with = "watts")] u8),
    Supply(Setpoint),
}

/// A preset's policies in port order, each with its discriminator.
mod policies {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::{Policy, PowerPolicy};

    #[derive(Serialize, Deserialize)]
    struct Tagged(#[serde(with = "Policy")] PowerPolicy);

    pub fn serialize<S: Serializer>(policies: &[PowerPolicy], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(policies.iter().copied().map(Tagged))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<PowerPolicy>, D::Error> {
        let tagged = Vec::<Tagged>::deserialize(d)?;
        Ok(tagged.into_iter().map(|Tagged(policy)| policy).collect())
    }
}

/// Name the wattage beside the mode.
mod watts {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Watts {
        watts: u8,
    }

    pub fn serialize<S: Serializer>(&watts: &u8, serializer: S) -> Result<S::Ok, S::Error> {
        Watts { watts }.serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u8, D::Error> {
        Watts::deserialize(deserializer).map(|Watts { watts }| watts)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    State,
    /// Stream state changes until the client disconnects.
    Watch,
    /// Prepare the whole selection on a dedicated connection. Closing it cancels preparation.
    Plan {
        operation: Operation,
        hubs: Vec<Selection>,
        #[serde(default, skip_serializing_if = "RestoreOptions::is_empty")]
        options: RestoreOptions,
    },
    /// The client must confirm erasure of the planned devices before sending this request.
    /// `options` overrides the restore settings for this request only.
    Restore {
        devices: Vec<Confirmed>,
        /// For a device without a confirmed build, prefer a new download over an older signed
        /// image.
        latest: bool,
        #[serde(default, skip_serializing_if = "RestoreOptions::is_empty")]
        options: RestoreOptions,
    },
    /// Repair the system and preserve user data.
    Revive {
        hubs: Vec<Selection>,
        latest: bool,
    },
    /// Withdraw this job while it waits for an image. Other users of the image keep it.
    CancelJob {
        id: u64,
    },
    /// Validate the whole selection before signalling DFU on any port.
    Dfu {
        hubs: Vec<Selection>,
    },
    Restart {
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
        port: Port,
        on: bool,
        /// To turn on a supply, echo the displayed setpoint.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        supply: Option<Setpoint>,
    },
    /// Cycle power on the selected attachments, retaining their funded shares.
    PowerCycle {
        hubs: Vec<Selection>,
    },
    SetPowerPolicy {
        hub: String,
        ports: Vec<Port>,
        #[serde(with = "Policy")]
        policy: PowerPolicy,
    },
    /// An empty label clears it.
    SetPortLabel {
        hub: String,
        port: Port,
        label: String,
    },
    /// Store the ports' power policies under a name, replacing a preset of that name.
    SavePreset {
        hub: String,
        name: String,
    },
    /// Keeps the preset's policies and its place as the boot preset.
    RenamePreset {
        hub: String,
        name: String,
        to: String,
    },
    /// Give every port its policy from a preset.
    ApplyPreset {
        hub: String,
        name: String,
    },
    RemovePreset {
        hub: String,
        name: String,
    },
    /// The preset whose policies the hub starts with, before any host connects. Without one
    /// every port starts on Automatic.
    SetBootPreset {
        hub: String,
        name: Option<String>,
    },
    /// Map Apple Debug USB to the primary USB 2 pair when enabled.
    DebugUsb {
        hub: String,
        port: Port,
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
    /// Whether the CLI and apps ask before an action that can damage equipment.
    SetConfirmation {
        hazard: Hazard,
        ask: bool,
    },
    /// Generate an identity when the agent has none.
    CreateSupervision,
    /// Check permission to import or export before asking for the archive password.
    CheckSupervisionAccess,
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
    /// Cancel an unneeded transfer or dismiss its error. Never delete a stored archive.
    CancelDownload {
        image: String,
    },
    RetryDownload {
        image: String,
    },
    /// Remove a stored archive.
    Remove {
        image: String,
    },
    Catalog,
    Diagnostics {
        hub: String,
    },
    /// Stream a port's voltage and events until the client disconnects.
    Timeline {
        hub: String,
        port: Port,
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

/// A port's voltage and events since the previous batch.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Timeline {
    /// Mean VBUS over the last 250 ms, restarting on a change of output or a gap.
    pub average_mv: Option<u32>,
    pub samples: Vec<TimelineSample>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CurrentSample {
    /// When the scan started, in Unix milliseconds.
    pub ms: u64,
    /// Signed connector current in µA, positive toward the device. Absent if the reading failed.
    pub ua: Option<i32>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TimelineSample {
    /// Unix time in milliseconds.
    pub ms: u64,
    /// Absent where a reading failed or samples are missing.
    /// Only on hubs with power monitors, when a new scan arrived with this sample.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<CurrentSample>,
    pub mv: Option<u16>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<TimelineEvent>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TimelineEvent {
    pub label: String,
    /// Only a PD contract has a voltage to compare with neighbouring contracts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract_mv: Option<u16>,
    pub fault: bool,
    /// True when the time marks a status observation instead of a sampled agreement.
    pub observed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Ok,
    FirmwareCurrent,
    Error(String),
    State(Box<State>),
    Catalog(Vec<CatalogModel>),
    Releases(Vec<Release>),
    /// Current instruction during preparation. An empty string clears it.
    Preparing(String),
    /// Devices ready for erase confirmation.
    Plan(RestorePlan),
    /// Updated attachments for a revive, including manual recovery transitions.
    Prepared(Vec<Selection>),
    Submission(Submission),
    Jobs(Vec<u64>),
    /// The supervision identity as a PKCS #12 archive, in base64.
    Supervision(String),
    Diagnostics(Box<Diagnostics>),
    Timeline(Timeline),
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

/// A device the operator confirmed for erasure.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Confirmed {
    pub ecid: String,
    /// The build selected from the device's offer. Absent when no release was known at confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Submission {
    /// Each confirmed ECID appears exactly once, with its job ID or a reason it couldn't start.
    pub jobs: BTreeMap<String, u64>,
    pub skipped: BTreeMap<String, String>,
}

impl Submission {
    pub fn warnings(&self) -> String {
        self.skipped
            .iter()
            .map(|(ecid, reason)| match u64::from_str_radix(ecid, 16) {
                Ok(id) => format!("Skipped {id:#X}. {reason}"),
                Err(_) => format!("Skipped {ecid}. {reason}"),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestorePlan {
    pub devices: Vec<Planned>,
    /// Effective settings at preparation, returned unchanged with the selected builds.
    pub options: RestoreOptions,
    /// One choice for the batch, only when the preference affects a known build.
    pub software: Option<SoftwareChoice>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SoftwareChoice {
    pub message: String,
    pub local: String,
    pub latest: String,
}

impl SoftwareChoice {
    fn for_devices(devices: &[Planned]) -> Option<Self> {
        let mut choices = devices
            .iter()
            .map(|device| device.offer.as_ref()?.alternatives());
        let (local, latest) = choices.clone().flatten().next()?;
        // Models can use different IPSWs for the same release.
        let same = |a: &Release, b: &Release| a.os == b.os && a.build == b.build;
        if !choices.all(|pair| pair.is_some_and(|(a, b)| same(a, local) && same(b, latest))) {
            return Some(Self {
                message: "Use downloaded software where available or get the latest release from Apple for each device.".into(),
                local: "Prefer Local".into(),
                latest: "Prefer Latest".into(),
            });
        }
        let use_build = local.version == latest.version;
        let label = |release: &Release| {
            let version = if use_build {
                &release.build
            } else {
                &release.version
            };
            format!("Use {version}")
        };
        let name = |release: &Release| {
            let title = format!("{} {}", release.os, release.version);
            if use_build {
                format!("{} ({})", title.trim(), release.build)
            } else {
                title.trim().to_owned()
            }
        };
        Some(Self {
            message: format!(
                "{} is already downloaded. {} is available from Apple.",
                name(local),
                name(latest)
            ),
            local: label(local),
            latest: label(latest),
        })
    }
}

impl RestorePlan {
    pub fn new(devices: Vec<Planned>, options: RestoreOptions) -> Self {
        Self {
            software: SoftwareChoice::for_devices(&devices),
            devices,
            options,
        }
    }

    pub fn request(&self, latest: bool) -> Request {
        Request::Restore {
            devices: self
                .devices
                .iter()
                .map(|device| Confirmed {
                    ecid: device.ecid.clone(),
                    build: device
                        .offer
                        .as_ref()
                        .and_then(|offer| offer.chosen(latest))
                        .map(|release| release.build.clone()),
                })
                .collect(),
            latest,
            options: self.options.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Planned {
    pub ecid: String,
    pub hub: String,
    pub port: Port,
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

impl Offer {
    /// An imported build can also be ahead of the public release.
    pub fn alternatives(&self) -> Option<(&Release, &Release)> {
        let (local, public) = (self.held.as_ref()?, self.latest.as_ref()?);
        (local.build != public.build).then_some((local, public))
    }

    pub fn chosen(&self, latest: bool) -> Option<&Release> {
        if latest && let Some((_, release)) = self.alternatives() {
            return Some(release);
        }
        self.held.as_ref().or(self.latest.as_ref())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    /// SHA-256 of the archive, when published by the catalog or verified locally.
    pub image: Option<String>,
    pub os: String,
    pub version: String,
    pub build: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogModel {
    /// Another catalog entry has the same display name.
    pub ambiguous: bool,
    pub kind: Option<DeviceKind>,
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
    pub confirmations: Confirmations,
    pub supervision: Supervision,
    pub missing: Vec<Prerequisite>,
    pub overall: Overall,
}

/// An action that can damage what's connected.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hazard {
    /// Setting a supply voltage, or applying a preset that has one.
    PowerSupply,
    /// Starting the hub with a preset that has a supply.
    BootPreset,
}

impl Hazard {
    fn message(self) -> &'static str {
        match self {
            Self::PowerSupply => "Incorrect voltage can damage connected equipment.",
            Self::BootPreset => {
                "These supplies start whenever the hub has power, even without a host. \
                 Incorrect voltage can damage connected equipment."
            }
        }
    }
}

/// What the CLI and apps say before each hazard, and whether they still ask. The agent
/// never asks. It carries out what it's sent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Confirmations {
    pub power_supply: Confirmation,
    pub boot_preset: Confirmation,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Confirmation {
    pub ask: bool,
    pub message: String,
}

impl Confirmations {
    pub fn new(asks: impl Fn(Hazard) -> bool) -> Self {
        let of = |hazard: Hazard| Confirmation {
            ask: asks(hazard),
            message: hazard.message().into(),
        };
        Self {
            power_supply: of(Hazard::PowerSupply),
            boot_preset: of(Hazard::BootPreset),
        }
    }

    pub fn of(&self, hazard: Hazard) -> &Confirmation {
        match hazard {
            Hazard::PowerSupply => &self.power_supply,
            Hazard::BootPreset => &self.boot_preset,
        }
    }
}

/// The host's state at a glance, as a menu bar or tray icon shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Overall {
    /// No hub is connected.
    #[default]
    Offline,
    Ready,
    /// A job or image download is under way.
    Busy,
    /// A hardware issue, a live prompt or an unsuccessful restore or revive needs attention.
    Attention,
}

/// One active or recent job. Its ID survives agent restarts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobRecord {
    pub id: u64,
    pub can_cancel: bool,
    pub kind: JobKind,
    pub hub: String,
    pub port: Port,
    /// Display name and hardware serial of the device identified by this run.
    pub device: Option<String>,
    pub serial: Option<String>,
    pub device_kind: Option<DeviceKind>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub operations: Vec<OperationSummary>,
    pub run: OperationRun,
}

impl JobRecord {
    pub fn succeeded(&self) -> bool {
        self.run.finished()
            && !self.operations.is_empty()
            && self
                .operations
                .iter()
                .all(|op| op.state == OperationState::Complete)
    }
}

/// Host defaults for restore and setup.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestoreSettings {
    pub shutdown_macs: bool,
    /// Run Advance Setup with `setup` after each erase.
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

/// Every port's power policy under a name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    /// In port order.
    #[serde(with = "policies")]
    pub policies: Vec<PowerPolicy>,
    /// The hub starts with these policies, before any host connects.
    pub boot: bool,
    /// The ports have these policies now.
    pub active: bool,
    /// Each port's policy as the apps show it, in port order.
    pub display: Vec<String>,
}

impl Preset {
    pub fn new(name: &str, policies: &[PowerPolicy], boot: bool, current: &[PowerPolicy]) -> Self {
        Self {
            name: name.into(),
            policies: policies.to_vec(),
            boot,
            active: policies == current,
            display: display::policies(policies),
        }
    }

    /// Applying it, or starting the hub with it, drives a port at a set voltage.
    pub fn supplies(&self) -> bool {
        self.policies
            .iter()
            .any(|policy| policy.setpoint().is_some())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HubView {
    pub serial: String,
    /// Empty for an unnamed hub.
    pub name: String,
    /// The name to show: `name`, or `Iasis` for an unnamed hub, with enough of the serial to
    /// tell apart connected hubs that share it.
    pub title: String,
    pub session: Option<u32>,
    /// Hardware version, or the hardware ID if the agent doesn't recognise it.
    pub hardware: Option<String>,
    /// Empty when the agent cannot read the firmware version.
    pub firmware: String,
    /// Bundled update, present when it differs from the installed firmware.
    pub update: Option<FirmwareUpdate>,
    /// The negotiated rate between the host and the hub.
    pub upstream_mbps: Option<u16>,
    pub supply: Supply,
    /// Fixed profiles the external supply offers.
    pub supply_profiles: Vec<SupplyProfile>,
    /// The profile in use, at the current the supply's cable can carry.
    pub supply_profile: Option<SupplyProfile>,
    /// Current the host's port advertises. Absent for default USB power.
    pub host_allowance_ma: Option<u16>,
    /// Current the ports share on host power.
    pub host_limit_ma: Option<u16>,
    /// Signed power at the external input, before the protected bus.
    pub measured_input_mw: Option<i32>,
    /// Power at the 5 connectors together, from the readings available.
    pub measured_output_mw: Option<i32>,
    /// Why attached devices go without power. Absent while the hub powers them all.
    pub shortage: Option<Shortage>,
    pub pool: Option<Pool>,
    /// Current monitors are fitted, even when a reading is unavailable.
    pub has_power_monitors: bool,
    /// Whether a host holds the firmware session.
    pub host: bool,
    /// Whether the host accepts restore requests from the hub button.
    pub restores: bool,
    pub brightness: u8,
    /// Saved presets, up to 4.
    pub presets: Vec<Preset>,
    /// No slot is free for another preset.
    pub presets_full: bool,
    pub ports: Vec<PortView>,
    /// Hub access error or the last button restore error.
    pub notice: Option<String>,
    /// The hub as the apps show it.
    pub display: HubDisplay,
}

impl HubView {
    pub fn unreadable(serial: String, notice: String) -> Self {
        Self {
            serial,
            name: String::new(),
            title: String::new(),
            session: None,
            hardware: None,
            firmware: String::new(),
            update: None,
            upstream_mbps: None,
            supply: Supply::Off,
            supply_profiles: Vec::new(),
            supply_profile: None,
            host_allowance_ma: None,
            host_limit_ma: None,
            measured_input_mw: None,
            measured_output_mw: None,
            shortage: None,
            pool: None,
            has_power_monitors: false,
            host: false,
            restores: false,
            brightness: 0,
            presets: Vec::new(),
            presets_full: false,
            ports: Vec::new(),
            notice: Some(notice),
            display: HubDisplay::default(),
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
    External,
    Host,
    Off,
}

/// Why the hub can't power everything attached. The hub, not each port, needs the power.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shortage {
    /// The upstream port supplies only the hub itself, so no port gets power.
    NoPower,
    /// Ports share the host power limit, which is reached.
    Limit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupplyProfile {
    pub millivolts: u16,
    pub milliamps: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pool {
    pub budget_mw: u32,
    /// Budget committed to the ports, including outstanding offers and conversion losses.
    pub reserved_mw: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PortView {
    pub number: Port,
    /// Saved on the hub, whatever is connected.
    pub label: Option<String>,
    pub generation: u32,
    pub enabled: bool,
    /// Firmware occupancy includes a supply or latched fault. USB can also be present without it.
    pub occupied: bool,
    /// One summary of the port for lists and icons. The fields below stay the record of their
    /// own facts, since several can hold at once.
    pub status: PortStatus,
    /// Device identity persists through restarts initiated by Iasis.
    pub device: Option<String>,
    pub kind: Option<DeviceKind>,
    /// The serial of a directly connected Iasis, matching its entry in `State::hubs`.
    pub downstream_hub: Option<String>,
    /// The USB function representing this port's device on the host.
    pub usb_device: Option<UsbIdentity>,
    /// Devices behind a third-party USB hub, in topology order.
    pub connected_devices: Vec<UsbIdentity>,
    /// What a USB PD device calls itself, which can be its charging controller.
    pub pd_partner: Option<UsbIdentity>,
    /// The connected CC pin, `CC1` or `CC2`.
    pub orientation: Option<String>,
    /// Only for a cable with a marker.
    pub cable: Option<Cable>,
    /// Signed connector current in µA, positive toward the device.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured_ua: Option<i32>,
    /// The model identifier, such as `Mac17,3`.
    pub model: Option<String>,
    /// USB serial for a peripheral, hub serial for Iasis, or a decoded Apple hardware serial.
    pub serial: Option<String>,
    /// Installed OS reported by a booted iPhone or iPad that trusts this host.
    pub system: Option<SystemVersion>,
    /// ECID as a 16-digit hex string.
    pub ecid: Option<String>,
    pub usb: Option<Usb>,
    /// The Apple device's mode, when it shows one on USB.
    pub mode: Option<DeviceMode>,
    pub light: Light,
    pub link: Option<UsbLink>,
    /// The link's signalling rate in Mb/s, when the host enumerated the device on it.
    pub link_mbps: Option<u16>,
    /// The host sees Apple Debug USB on this port. It can sit beside a direct link, so it
    /// doesn't say how `link` is carried.
    pub debug_usb: bool,
    /// The enabled output switch. A port can stay on the host after PD IN is connected.
    pub feed: Supply,
    pub power: Option<PortPower>,
    /// The physical port is available for power commands, even if empty.
    pub switchable: bool,
    pub power_cycle: bool,
    #[serde(with = "Policy")]
    pub power_policy: PowerPolicy,
    pub reserved_mw: u32,
    /// Signed connector power, positive toward the device.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured_mw: Option<i32>,
    /// Fault text shared with the hub screen.
    pub fault: Option<String>,
    /// Enter DFU, skip a confirmed DFU attachment, or block the selection.
    pub dfu: Option<DfuAction>,
    /// Standalone setup with the current defaults. Absent while checking or unavailable.
    pub advance_setup: Option<SetupAction>,
    pub restart: bool,
    /// Enables both restore and revive.
    pub restore: bool,
    /// The job shown on this attachment. Detailed steps live in job history.
    pub job: Option<u64>,
    /// Image ID for a restore waiting on a download. Match it to [`Images::fetch`].
    pub awaiting: Option<String>,
    pub operations: Vec<OperationSummary>,
    /// A limitation of the current connection, independent of any job.
    pub hint: Option<Hint>,
    /// ID of the host prerequisite blocking this restore.
    pub needs: Option<String>,
    /// The port as the apps show it.
    pub display: PortDisplay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PortStatus {
    /// The port is switched off.
    Off,
    /// `fault` says what.
    Fault,
    /// A restore waits for the image `awaiting` names.
    WaitingForImage,
    Working {
        kind: JobKind,
        percent: Option<u8>,
        finish_at: Option<DateTime<Utc>>,
    },
    Restarting,
    EnteringDfu,
    /// The hub signalled DFU, but the host hasn't seen the device enter it.
    DfuUnconfirmed,
    /// The operation whose result the port should show.
    Finished {
        kind: JobKind,
    },
    /// VBUS relative to the live setpoint.
    Supplying {
        voltage: SupplyVoltage,
    },
    /// Nothing is attached.
    Empty,
    /// The port is enabled and waiting for power. See [`HubView::shortage`].
    WaitingForPower,
    /// The Mac reports that this connector can't take it into DFU.
    NotDfuPort,
    /// The host is still identifying a new attachment.
    Identifying,
    /// An unidentified Apple device answers the hub but shows nothing on USB.
    WaitingForUsb,
    /// Only Debug USB has appeared and the device hasn't identified itself.
    WaitingForDevice,
    /// An idle device in DFU.
    Dfu,
    /// An idle device in recovery.
    Recovery,
    /// A device or charger is attached and nothing is pending.
    Idle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupplyVoltage {
    AtSetpoint,
    Below,
    Above,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hint {
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationState {
    Running,
    Complete,
    Intervention,
    Failed,
    Unconfirmed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationSummary {
    pub kind: JobKind,
    pub state: OperationState,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl PortView {
    /// A function mapped by the host, including one still waiting for a Windows driver.
    pub fn has_usb(&self) -> bool {
        self.usb_device.is_some() || self.usb == Some(Usb::InterfaceUnavailable)
    }

    pub fn operation(&self) -> Option<&OperationSummary> {
        match self.status {
            PortStatus::Working { kind, .. } | PortStatus::Finished { kind } => {
                self.operations.iter().find(|op| op.kind == kind)
            }
            _ => None,
        }
    }

    pub fn intervention(&self) -> Option<&str> {
        self.operation()
            .filter(|op| op.state == OperationState::Intervention)
            .map(|op| op.detail.as_deref().unwrap_or(&op.status))
    }

    pub fn connection_hint(&self, supply: Supply) -> Option<Hint> {
        let (title, detail) = match self.status {
            PortStatus::WaitingForPower if supply == Supply::External => (
                "Waiting for power",
                "Disconnect another device or use a higher-wattage power supply.",
            ),
            PortStatus::WaitingForPower if supply == Supply::Off => {
                ("Waiting for power", "Connect external power.")
            }
            PortStatus::WaitingForPower => (
                "Waiting for power",
                "Connect external power or disconnect another device.",
            ),
            PortStatus::NotDfuPort => (
                "Not the DFU port",
                "Move the cable to the device's DFU port to restore or revive it.",
            ),
            PortStatus::WaitingForUsb => (
                "Waiting for USB",
                "Turn on or unlock the device and check the USB connection.",
            ),
            PortStatus::WaitingForDevice => (
                "Waiting for device",
                "Turn on or unlock the device so it can be identified.",
            ),
            _ => return None,
        };
        Some(Hint {
            title: title.into(),
            detail: detail.into(),
        })
    }
}

/// An Apple device's mode, as a port shows it. Debug USB isn't one: see
/// [`PortView::debug_usb`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceMode {
    Dfu,
    /// Waiting to switch from Port DFU to DFU.
    PortDfu,
    Recovery,
    Restore,
    Booted,
}

/// Presentation hint for the device's icon. Capabilities are reported separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    /// A Mac whose form isn't known.
    Mac,
    #[serde(rename = "macbook")]
    MacBook,
    MacMini,
    MacStudio,
    MacPro,
    #[serde(rename = "imac")]
    IMac,
    #[serde(rename = "ipad")]
    IPad,
    #[serde(rename = "iphone")]
    IPhone,
    #[serde(rename = "ipod")]
    IPod,
    #[serde(rename = "homepod")]
    HomePod,
    #[serde(rename = "homepod_mini")]
    HomePodMini,
    AppleTv,
    AppleWatch,
    AppleVision,
    UsbHub,
    /// Another hub, wired to this port by its host port. The port takes that hub's title and
    /// serial, and the hub's own view lists what's attached to it.
    Iasis,
}

impl DeviceKind {
    pub fn is_mac(self) -> bool {
        matches!(
            self,
            Self::Mac | Self::MacBook | Self::MacMini | Self::MacStudio | Self::MacPro | Self::IMac
        )
    }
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

/// A reported mode may outlive the USB attachment or be busy with a job.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DfuAction {
    Enter,
    Complete,
}

/// How a supported device participates in an Advance Setup selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupAction {
    /// Open a paired session to find out whether work remains.
    Check,
    /// The next requested step is known to be outstanding.
    Advance,
    /// Leave this device out of the request.
    Complete,
}

/// A device action the agent is waiting for before it can open a paired session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairingPrompt {
    Trust,
    Unlock,
}

impl PairingPrompt {
    pub fn recovery_instruction(self) -> &'static str {
        match self {
            Self::Trust => "Tap Trust or manually enter recovery mode.",
            Self::Unlock => "Unlock the device or manually enter recovery mode.",
        }
    }

    pub fn instruction(self, step: StepKind) -> &'static str {
        if step == StepKind::Restore {
            return self.recovery_instruction();
        }
        match self {
            Self::Trust => "Tap Trust on the device.",
            Self::Unlock => "Unlock the device.",
        }
    }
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
    /// When installation succeeded, if the restore continues through first boot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed_at: Option<DateTime<Utc>>,
    /// The device's erase checkpoint, independent of the installation result.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub erase: Option<EraseVerdict>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<SystemVersion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<SetupLanguage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<Progress>,
    /// What the agent is waiting for on the device.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<PairingPrompt>,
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
            Self::Unconfirmed => f.write_str("Erase not confirmed"),
        }
    }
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

impl std::fmt::Display for StepState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Pending => "pending",
            Self::NotStarted => "not started",
            Self::Active => "in progress",
            Self::Complete => "complete",
            Self::Failed => "failed",
            Self::Unconfirmed => "unconfirmed",
            Self::OnDevice => "incomplete",
            Self::Skipped => "skipped",
        })
    }
}

impl OperationStep {
    pub fn restarting(&self) -> bool {
        self.state == StepState::Active && self.installed_at.is_some()
    }
}

impl std::fmt::Display for OperationStep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.restarting() {
            write!(f, "{}: restarting", self.kind)?;
        } else {
            write!(f, "{}: {}", self.kind, self.state)?;
        }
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

impl OperationSummary {
    fn from_steps(steps: &[OperationStep]) -> Self {
        use OperationState as S;
        let kind = steps[0].kind.operation();
        let step = steps
            .iter()
            .find(|s| !matches!(s.state, StepState::Skipped | StepState::Complete));
        let Some(step) = step else {
            let (state, status, detail) = match &steps[0].erase {
                Some(erase @ EraseVerdict::Failed { .. }) => (
                    S::Failed,
                    "Failed",
                    Some(format!("Installation complete. {erase}")),
                ),
                Some(EraseVerdict::Unconfirmed) => (
                    S::Unconfirmed,
                    "Unconfirmed",
                    Some("Installation complete. Erase not confirmed.".into()),
                ),
                _ => (S::Complete, "Complete", None),
            };
            return Self {
                kind,
                state,
                status: status.into(),
                detail,
            };
        };
        let mut detail = step.error.clone();
        let (mut state, mut status) = match step.state {
            StepState::Pending | StepState::Active if let Some(prompt) = step.prompt => {
                detail = Some(prompt.instruction(step.kind).into());
                let action = match prompt {
                    PairingPrompt::Trust => "Tap Trust",
                    PairingPrompt::Unlock => "Unlock",
                };
                (S::Intervention, action.into())
            }
            StepState::Pending => (S::Running, "Preparing…".into()),
            StepState::Active if step.restarting() => (S::Running, "Restarting".into()),
            StepState::Active => {
                detail = step
                    .progress
                    .as_ref()
                    .map(|p| p.name.clone())
                    .filter(|s| !s.is_empty());
                let status = step
                    .progress
                    .as_ref()
                    .filter(|p| p.percent > 0)
                    .map_or_else(|| "In progress".into(), |p| format!("{}%", p.percent));
                (S::Running, status)
            }
            StepState::OnDevice => (S::Intervention, "Finish on Device".into()),
            StepState::Failed => (S::Failed, "Failed".into()),
            StepState::NotStarted => (S::Failed, "Didn't start".into()),
            StepState::Unconfirmed if step.installed_at.is_some() => {
                (S::Unconfirmed, "Check device".into())
            }
            StepState::Unconfirmed => (S::Unconfirmed, "Unconfirmed".into()),
            StepState::Skipped | StepState::Complete => unreachable!(),
        };

        // Erasure can succeed even when the installation doesn't finish.
        if matches!(step.state, StepState::Failed | StepState::Unconfirmed)
            && let Some(erase) = &step.erase
        {
            if matches!(erase, EraseVerdict::Failed { .. }) {
                state = S::Failed;
                status = "Failed".into();
            }
            detail = Some(match detail {
                Some(reason) => format!("{erase}. {reason}"),
                None => erase.to_string(),
            });
        }
        Self {
            kind,
            state,
            status,
            detail,
        }
    }
}

impl OperationRun {
    /// Include completed operations and the current one. Later steps may never run.
    pub fn operations(&self) -> Vec<OperationSummary> {
        let mut operations = Vec::new();
        for steps in self
            .steps
            .chunk_by(|a, b| a.kind.operation() == b.kind.operation())
        {
            if steps.iter().all(|s| s.state == StepState::Skipped) {
                continue;
            }
            operations.push(OperationSummary::from_steps(steps));
            if steps
                .iter()
                .any(|s| matches!(s.state, StepState::Active | StepState::Pending))
            {
                break;
            }
        }
        operations
    }

    pub fn prompt(&self) -> Option<PairingPrompt> {
        self.steps.iter().find_map(|step| step.prompt)
    }

    pub fn device_ecid(&self) -> Option<u64> {
        u64::from_str_radix(self.ecid.as_deref()?, 16).ok()
    }

    pub fn active_restore(&self) -> Option<&OperationStep> {
        self.steps.iter().find(|step| {
            step.state == StepState::Active
                && step.installed_at.is_none()
                && matches!(step.kind, StepKind::Restore | StepKind::Revive)
        })
    }

    pub fn finished(&self) -> bool {
        self.steps
            .iter()
            .all(|step| !matches!(step.state, StepState::Pending | StepState::Active))
    }

    pub fn installed(&self) -> bool {
        self.steps.first().is_some_and(|step| {
            step.kind == StepKind::Restore
                && (step.state == StepState::Complete || step.installed_at.is_some())
        })
    }

    pub fn erase_unconfirmed(&self) -> bool {
        self.installed() && self.steps[0].erase == Some(EraseVerdict::Unconfirmed)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Images {
    /// Why the agent cannot access the image store.
    pub error: Option<String>,
    pub images: Vec<Image>,
    pub fetch: Option<Fetch>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Image {
    /// The SHA-256 of the archive, also used for in-progress downloads.
    pub id: String,
    pub os: String,
    pub version: String,
    pub build: String,
    pub bytes: u64,
    pub summary: Option<String>,
    pub models: Vec<CatalogModel>,
    pub ready: bool,
    pub error: Option<String>,
    pub path: Option<String>,
    /// A restore is waiting for the download or reading the archive.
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
    pub port: Port,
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
    /// The certificate's SHA-256 digest in colon-separated hex.
    pub fingerprint: Option<String>,
    pub problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Diagnostics {
    /// Raw IasisOS status follows the firmware's protocol version.
    pub status: Status,
    /// The hub's USB 2 hub function.
    pub hub: Topology,
    pub upstream_mbps: Option<u16>,
    /// Why the host can't match USB devices to ports, if it can't.
    pub unmapped: Option<String>,
    pub ports: Vec<PortUsb>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortUsb {
    pub number: Port,
    pub usb2: Topology,
    pub superspeed: Companion,
    /// USB enumeration can be empty even with a device physically attached.
    pub devices: Vec<UsbDevice>,
    /// Why `iasis dfu` would refuse this port, from the same check the command makes. Absent
    /// when it would signal DFU.
    pub dfu_refusal: Option<String>,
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
pub struct UsbIdentity {
    /// The vendor ID's holder, which can differ from the device's brand.
    pub vendor: Option<String>,
    pub vendor_id: u16,
    pub product_id: u16,
    pub product: Option<String>,
}

/// What a cable's marker says it carries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cable {
    pub active: bool,
    /// False when the plug needs continuous VCONN or its termination is reserved.
    pub supported: bool,
    /// 0 for an active cable that doesn't carry power.
    pub milliamps: Option<u16>,
    /// USB signalling per lane, such as `10 Gb/s (Gen 2)`.
    pub usb: Option<String>,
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
