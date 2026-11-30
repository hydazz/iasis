#![no_std]

//! USB management messages shared by the host and RP2354.

mod display;

pub use display::{HostRp, Milli, PortMask};

use postcard_schema::{
    Schema,
    key::Key,
    schema::{DataModelType, NamedType},
};
use serde::{Deserialize, Serialize};

pub const PORT_COUNT: usize = 5;
/// Bump for a semantic change the schema cannot express, such as a change of units.
const REVISION: &str = "iasis/2";
/// Hash of the versioned message schemas and REVISION.
pub const VERSION: u16 = {
    let key = Key::for_path::<Messages>(REVISION).to_bytes();
    u16::from_le_bytes([
        key[0] ^ key[2] ^ key[4] ^ key[6],
        key[1] ^ key[3] ^ key[5] ^ key[7],
    ])
};
type Messages = (Status, HostReport, HostControl, PortCommand, Setting);
pub const MAX_PACKET: usize = 1408;
pub const INTERFACE: u8 = 0;
pub const GET_INFO: u8 = 1;
pub const GET_STATUS: u8 = 2;
pub const ENTER_BOOTLOADER: u8 = 3;
pub const PORT_COMMAND: u8 = 4;
pub const HOST_REPORT: u8 = 6;
pub const HOST_CONTROL: u8 = 7;
pub const SETTINGS: u8 = 8;
/// Read the hub log. `wValue` is the low 16 bits of the position to read from, and
/// [`VERSION`] doesn't cover the reply, so any host can read any hub's log. A hub that
/// doesn't hold that position replies from its oldest entry.
pub const GET_LOG: u8 = 9;
/// The longest entry, with its newline.
pub const LOG_ENTRY_MAX: usize = 200;
/// Interface 1 announces the latest status revision as a little-endian u32. Read status for
/// the matching state.
pub const EVENT_INTERFACE: u8 = 1;
pub const EVENT_ENDPOINT: u8 = 0x81;
pub const EVENT_SIZE: usize = 4;
pub const HUB_NAME_MAX: usize = 16;
pub const BRIGHTNESS_DEFAULT: u8 = 50;
pub const BRIGHTNESS_MIN: u8 = 10;
pub const BRIGHTNESS_MAX: u8 = 100;
pub const RESTORE_ARM_MS: u64 = 20_000;
pub const HOST_SESSION_MS: u64 = 3000;
pub const REQUEST_MS: u64 = 15_000;

// pid.codes IDs reserved for private experimentation.
pub const DEVELOPMENT_VID: u16 = 0x1209;
pub const DEVELOPMENT_PID: u16 = 0x0001;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct Port(u8);

impl Schema for Port {
    const SCHEMA: &'static NamedType = &NamedType {
        name: "Port",
        ty: &DataModelType::U8,
    };
}

impl Port {
    pub const ALL: [Self; PORT_COUNT] = [Self(1), Self(2), Self(3), Self(4), Self(5)];

    pub const fn number(self) -> u8 {
        self.0
    }

    pub const fn index(self) -> usize {
        self.0 as usize - 1
    }
}

impl TryFrom<u8> for Port {
    type Error = &'static str;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1..=5 => Ok(Self(value)),
            _ => Err("physical port must be 1 through 5"),
        }
    }
}

impl From<Port> for u8 {
    fn from(port: Port) -> Self {
        port.number()
    }
}

/// Append new fields at the end. Existing readers use Info::decode to read their known
/// prefix from any firmware version.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct Info {
    pub protocol: u16,
    pub firmware: [u16; 3],
    pub build: Build,
    pub debug_assertions: bool,
    pub name: HubName,
}

impl Info {
    pub fn decode(data: &[u8]) -> Result<Self, Malformed> {
        postcard::take_from_bytes(data)
            .map(|(info, _)| info)
            .map_err(|_| Malformed)
    }
}

/// The start of every [`GET_LOG`] reply, followed by whole entries. Reading changes nothing,
/// so a failed read can be repeated. This layout is fixed. A different one needs another
/// request number.
///
/// Each entry is `<uptime in microseconds> <level> <text>\n` in printable ASCII. The text is
/// for people and can change in any release.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LogHeader {
    /// Random at each start. Compare positions and uptimes only within one boot.
    pub boot: u32,
    /// Position of the oldest entry the hub holds. A position counts every byte logged since
    /// boot. The hub holds less than 64 KiB, so each has different low 16 bits.
    pub oldest: u64,
    /// Position of the first byte after this header. The log lost any entries between the
    /// position a reader wanted and `oldest`.
    pub start: u64,
    /// Hub uptime when it prepared this reply, in microseconds.
    pub uptime_us: u64,
}

impl LogHeader {
    pub const BYTES: usize = 28;

    pub fn encode(self) -> [u8; Self::BYTES] {
        let mut bytes = [0; Self::BYTES];
        bytes[..4].copy_from_slice(&self.boot.to_le_bytes());
        bytes[4..12].copy_from_slice(&self.oldest.to_le_bytes());
        bytes[12..20].copy_from_slice(&self.start.to_le_bytes());
        bytes[20..].copy_from_slice(&self.uptime_us.to_le_bytes());
        bytes
    }

    /// Split a reply into its header and entries.
    pub fn decode(reply: &[u8]) -> Result<(Self, &[u8]), Malformed> {
        let (boot, rest) = reply.split_first_chunk().ok_or(Malformed)?;
        let (oldest, rest) = rest.split_first_chunk().ok_or(Malformed)?;
        let (start, rest) = rest.split_first_chunk().ok_or(Malformed)?;
        let (uptime_us, entries) = rest.split_first_chunk().ok_or(Malformed)?;
        let header = Self {
            boot: u32::from_le_bytes(*boot),
            oldest: u64::from_le_bytes(*oldest),
            start: u64::from_le_bytes(*start),
            uptime_us: u64::from_le_bytes(*uptime_us),
        };
        Ok((header, entries))
    }
}

/// [`VERSION`] doesn't cover this either. The hub sends only its letter.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    /// A failure worth keeping when older entries are dropped.
    Error,
    Warning,
    Info,
}

impl LogLevel {
    pub const fn letter(self) -> char {
        match self {
            Self::Error => 'E',
            Self::Warning => 'W',
            Self::Info => 'I',
        }
    }

    pub fn read(letter: &str) -> Option<Self> {
        match letter {
            "E" => Some(Self::Error),
            "W" => Some(Self::Warning),
            "I" => Some(Self::Info),
            _ => None,
        }
    }
}

/// The GNU build ID of the linked IasisOS image.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct Build(pub [u8; 20]);

impl core::fmt::Display for Build {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        for byte in &self.0[..4] {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct PortFaults {
    pub power: bool,
    pub cc: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct FaultSample {
    pub uptime_ms: u64,
    pub state: PortState,
    pub vbus_mv: Option<u16>,
    pub faults: Option<PortFaults>,
    pub contract: Option<FaultContract>,
    pub target: Option<FaultContract>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct FaultContract {
    pub millivolts: u16,
    pub operating_ma: u16,
    pub limit_ma: u16,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct PortStatus {
    /// VBUS estimated from the connector's uncalibrated divider.
    pub vbus_mv: Option<u16>,
    /// Connector voltage is within the window for the active supply and contract.
    pub vbus_ok: bool,
    /// Fault pins as last read. `power` can pulse without a fault.
    pub faults: Option<PortFaults>,
    pub fusb_device_id: Option<u8>,
    pub enabled: bool,
    pub generation: u32,
    /// Hub uptime when this attachment began, in milliseconds modulo 2^32.
    pub attached_ms: u32,
    pub state: PortState,
    pub orientation: Option<Orientation>,
    pub error: Option<PortError>,
    pub command_id: u32,
    pub command_result: CommandResult,
    pub supply: Supply,
    pub restore: Option<RestoreStatus>,
    pub pd_source_pdos: [u32; 4],
    pub pd_request: Option<u32>,
    /// Brick capacity committed to this port, including the stage and output path loss.
    pub allocated_mw: u32,
    pub contract_mv: u16,
    pub contract_ma: u16,
    pub pd_transition: bool,
    pub demand: Demand,
    pub fault_sample: Option<FaultSample>,
    /// Faults that ended an attachment since boot, including latched faults.
    pub recoveries: u16,
    /// PD frames retransmitted after a busy controller refused a FIFO write.
    pub pd_write_retries: u16,
    pub hard_resets_sent: u16,
    pub hard_resets_received: u16,
    pub requests_rejected: u16,
    pub debug_actions: DebugActions,
    /// Downstream link speed. None means the hub could not be read.
    pub link: Option<Link>,
    /// USB enumeration reported by the current host for this attachment.
    pub observed: Option<Observed>,
    pub restore_access: RestoreAccess,
    /// Last known target ECID on this attachment. Retained through host disconnect and USB
    /// re-enumeration.
    pub ecid: Option<u64>,
    /// Last DFU or reboot awaiting observation or expiry.
    pub request: Option<Request>,
    /// Image download progress in percent while the host is fetching it.
    pub fetch: Option<u8>,
}

/// Default current reserved for a charging port at 5 V before PD negotiation.
pub const USB_DEFAULT_MA: u16 = 900;

/// Sink demand inferred from accepted requests on the charging supply.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum Demand {
    /// No accepted request on brick power.
    #[default]
    Unknown,
    /// The sink has requested less than the advertised limit.
    Satisfied,
    /// The sink has reached an offer limit or reported a capability mismatch.
    AtLimit,
    /// The sink reached a highest-power offer and the pool could increase its share.
    Shortfall,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum AppleMode {
    Dfu,
    PortDfu,
    Recovery,
    /// Apple Debug USB with the target's mode unconfirmed.
    Kis,
    KisDfu,
    Restore,
    Booted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum Usb {
    /// Nothing enumerated. A power-only cable and a target with inactive USB look alike.
    Absent,
    /// A device outside the supported Apple USB modes.
    Other,
    /// The host cannot attribute a single target to the connector.
    Ambiguous,
    Apple(AppleMode),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct Observed {
    pub usb: Usb,
    pub ecid: Option<u64>,
}

impl Observed {
    pub fn dfu(&self) -> bool {
        matches!(self.usb, Usb::Apple(AppleMode::Dfu | AppleMode::KisDfu))
    }

    /// Retain the last known target across USB mode changes. Port DFU reports the
    /// controller's own ECID.
    pub fn identity(&self, known: Option<u64>) -> Option<u64> {
        match (self.usb, self.ecid) {
            (Usb::Other | Usb::Ambiguous, _) => None,
            (Usb::Apple(mode), Some(ecid)) if mode != AppleMode::PortDfu && ecid != 0 => Some(ecid),
            _ => known,
        }
    }
}

/// DFU or reboot sent over PD. Only USB enumeration can confirm the target's mode.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct Request {
    pub action: PortAction,
    /// Hub uptime when the request went out.
    pub at_ms: u64,
}

impl Request {
    pub fn pending(&self, uptime_ms: u64) -> bool {
        uptime_ms.saturating_sub(self.at_ms) < REQUEST_MS
    }
}

/// The USB link reported by the downstream hub port.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum Link {
    Down,
    Usb2,
    Usb3,
}

pub const MAX_ACTIONS: usize = 12;

/// Get Action List describes a single connector. Different ports on the same Mac can report
/// different actions.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum DebugActions {
    #[default]
    Pending,
    /// No action-list reply after discovery.
    Silent,
    /// The action IDs the port lists, zero padded.
    Listed([u16; MAX_ACTIONS]),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum Hue {
    Off,
    Red,
    Green,
    White,
    Blue,
    Amber,
    Purple,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct Light {
    pub hue: Hue,
    pub pulse: bool,
    /// Dim while waiting for power, independently of button selection.
    pub dim: bool,
}

pub const IDENTIFY_MS: u32 = 3000;

impl PortStatus {
    /// Allow the host time to identify a new target over USB after the PD probe gets no
    /// response.
    pub fn identifying(&self, now: u64, host: bool) -> bool {
        match self.debug_actions {
            DebugActions::Pending => true,
            DebugActions::Silent => {
                host && self.restore_access == RestoreAccess::Unavailable
                    && self.observed.is_none_or(|seen| seen.usb == Usb::Absent)
                    && (now as u32).wrapping_sub(self.attached_ms) < IDENTIFY_MS
            }
            DebugActions::Listed(_) => false,
        }
    }

    pub fn operable(&self) -> bool {
        self.lists(PortAction::Dfu)
            || self.lists(PortAction::Reboot)
            || self.restore_access != RestoreAccess::Unavailable
    }

    pub fn light(&self, now: u64, host: bool) -> Light {
        let light = |hue, pulse| Light {
            hue,
            pulse,
            dim: false,
        };
        if self.error.is_some() || self.state == PortState::Fault {
            return light(Hue::Red, false);
        }
        if !self.occupied() {
            return light(Hue::Off, false);
        }
        match self.restore.map(|job| job.phase) {
            Some(RestorePhase::Preparing | RestorePhase::Running) => {
                return light(Hue::Purple, true);
            }
            Some(RestorePhase::Reported) => return light(Hue::Green, false),
            Some(RestorePhase::Failed) => return light(Hue::Red, false),
            // A missing restore result leaves the LED free to show the target's current USB
            // mode.
            Some(RestorePhase::Unconfirmed) | None => {}
        }
        if self.fetch.is_some() {
            return light(Hue::Purple, true);
        }
        match self.observed.map(|seen| seen.usb) {
            Some(Usb::Apple(AppleMode::Dfu | AppleMode::KisDfu | AppleMode::Recovery)) => {
                return light(Hue::Blue, false);
            }
            // The host can observe a restore started outside Iasis.
            Some(Usb::Apple(AppleMode::Restore)) => return light(Hue::Purple, true),
            _ => {}
        }
        match self.request.map(|request| request.action) {
            Some(PortAction::Reboot) => return light(Hue::Amber, true),
            Some(_) => return light(Hue::Blue, true),
            None => {}
        }
        match self.state {
            PortState::WaitingPower => Light {
                hue: Hue::Amber,
                pulse: false,
                dim: true,
            },
            PortState::Ready | PortState::Contract if !self.identifying(now, host) => light(
                if self.operable() {
                    Hue::Green
                } else {
                    Hue::White
                },
                false,
            ),
            _ => light(Hue::Off, false),
        }
    }

    /// Include a disconnected port while its fault remains latched.
    pub fn occupied(&self) -> bool {
        self.error.is_some()
            || match self.state {
                PortState::Disabled | PortState::Unattached => false,
                PortState::WaitingPower | PortState::Discharging => self.orientation.is_some(),
                _ => true,
            }
    }

    pub fn usb_connected(&self) -> bool {
        matches!(self.link, Some(Link::Usb2 | Link::Usb3))
            || self.observed.is_some_and(|seen| seen.usb != Usb::Absent)
    }

    /// Require DFU USB as well as DFU. Some Macs will enter DFU when signalled on a
    /// connector that cannot carry their DFU traffic.
    pub fn lists(&self, action: PortAction) -> bool {
        match (self.debug_actions, action.debug_action()) {
            (DebugActions::Listed(list), Some(id)) => {
                list.contains(&id) && (action != PortAction::Dfu || list.contains(&DFU_USB))
            }
            _ => false,
        }
    }

    pub fn offers(&self, action: PortAction) -> bool {
        self.state == PortState::Contract && self.lists(action)
    }

    /// This port lists DFU or reboot but cannot carry the target's DFU USB.
    pub fn dfu_on_another_port(&self) -> bool {
        match self.debug_actions {
            DebugActions::Listed(list) => {
                !list.contains(&DFU_USB)
                    && [PortAction::Dfu, PortAction::Reboot]
                        .into_iter()
                        .filter_map(PortAction::debug_action)
                        .any(|id| list.contains(&id))
            }
            _ => false,
        }
    }

    /// Check that the device's observed USB mode and ECID match the host's proposed restore
    /// route.
    pub fn restore_target_seen(&self) -> bool {
        let Some(seen) = self.observed else {
            return false;
        };
        let mode = match self.restore_access {
            RestoreAccess::InDfu => seen.dfu(),
            RestoreAccess::InRecovery => seen.usb == Usb::Apple(AppleMode::Recovery),
            RestoreAccess::EnterRecovery => seen.usb == Usb::Apple(AppleMode::Booted),
            RestoreAccess::Unavailable | RestoreAccess::EnterDfu => false,
        };
        mode && seen.ecid.is_some_and(|id| id != 0 && Some(id) == self.ecid)
    }

    pub fn in_restorable_mode(&self) -> bool {
        matches!(
            self.restore_access,
            RestoreAccess::InDfu | RestoreAccess::InRecovery
        ) && self.restore_target_seen()
    }

    /// The host is preparing or running a restore on the target.
    pub fn operating(&self) -> bool {
        self.restore
            .is_some_and(|job| matches!(job.phase, RestorePhase::Preparing | RestorePhase::Running))
    }

    /// During a restore, the port keeps its supply path and refuses DFU and reboot.
    pub fn restoring(&self) -> bool {
        self.restore
            .is_some_and(|job| job.phase == RestorePhase::Running)
    }

    pub fn short(&self) -> bool {
        self.occupied() && self.demand == Demand::Shortfall
    }

    pub fn latch_fault(&mut self, error: PortError, sample: FaultSample) {
        if self.fault_sample.is_none() {
            self.error = Some(error);
            self.fault_sample = Some(sample);
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum Gesture {
    Dfu,
    Reboot,
    Restore,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct ButtonEvent {
    pub id: u32,
    pub session: Option<u32>,
    pub gesture: Gesture,
    pub ports: u8,
    pub generations: [u32; PORT_COUNT],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct RestoreArm {
    pub session: u32,
    pub id: u32,
    pub ports: u8,
    pub generations: [u32; PORT_COUNT],
    /// Deadline in hub uptime milliseconds.
    pub expires: u64,
}

impl RestoreArm {
    pub fn prepared(&self, status: &Status) -> bool {
        self.ports != 0 && self.changed(status).is_none()
    }

    /// Report the first armed attachment that changed or left its restorable mode. PD
    /// renegotiation alone preserves the arm.
    pub fn changed(&self, status: &Status) -> Option<Port> {
        let held = status.held_mask();
        Port::ALL.into_iter().find(|p| {
            let i = p.index();
            let port = &status.ports[i];
            self.ports & (1 << i) != 0
                && (held & (1 << i) == 0
                    || self.generations[i] != port.generation
                    || !port.in_restorable_mode())
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum RestoreDecision {
    Confirmed(RestoreArm),
    /// The button cancelled the erase or the host session ended.
    Cancelled(RestoreArm),
    Expired(RestoreArm),
    /// The target changed or left DFU or recovery before confirmation.
    Changed {
        arm: RestoreArm,
        port: Port,
    },
}

impl RestoreDecision {
    pub fn arm(&self) -> RestoreArm {
        match *self {
            Self::Confirmed(arm) | Self::Cancelled(arm) | Self::Expired(arm) => arm,
            Self::Changed { arm, .. } => arm,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct HostSession {
    pub id: u32,
    pub restore_ready: bool,
    pub internet_sharing: bool,
    /// Estimated seconds until the last active restore or revive on this hub finishes.
    pub restore_remaining_secs: Option<u32>,
}

/// Restore routes available to the host on this attachment.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum RestoreAccess {
    #[default]
    Unavailable,
    EnterDfu,
    InDfu,
    EnterRecovery,
    InRecovery,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct PortReport {
    pub generation: u32,
    pub observed: Observed,
    pub restore_access: RestoreAccess,
    pub restore: Option<RestoreStatus>,
    /// Percent of this target's restore image fetched so far.
    pub fetch: Option<u8>,
}

/// Full snapshot. Each accepted report replaces the previous one and renews the session.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct HostReport {
    pub session: HostSession,
    pub ports: [Option<PortReport>; PORT_COUNT],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum HostControl {
    Arm(RestoreArm),
    End(u32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum RestorePhase {
    /// The host can still send DFU and reboot while it prepares the target and image.
    Preparing,
    /// A restore worker owns the target.
    Running,
    Reported,
    /// Job updates stopped before a terminal result.
    Unconfirmed,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct RestoreStatus {
    pub ecid: u64,
    pub phase: RestorePhase,
    /// Overall job progress. Only a reported completion reaches 100.
    pub progress: u8,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum Supply {
    #[default]
    Off,
    HostPresence,
    Brick,
}

/// A hub name that fits the screen. An empty name selects the factory default.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct HubName([u8; HUB_NAME_MAX]);

impl Schema for HubName {
    const SCHEMA: &'static NamedType = &NamedType {
        name: "HubName",
        ty: &DataModelType::String,
    };
}

impl HubName {
    pub fn new(name: &str) -> Result<Self, &'static str> {
        if name.len() > HUB_NAME_MAX
            || name.starts_with(' ')
            || name.ends_with(' ')
            || !name.bytes().all(|b| (b' '..=b'~').contains(&b))
        {
            return Err(
                "use up to 16 printable ASCII characters without leading or trailing spaces",
            );
        }
        let mut bytes = [0; HUB_NAME_MAX];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        Ok(Self(bytes))
    }

    pub fn as_str(&self) -> &str {
        let end = self.0.iter().position(|&b| b == 0).unwrap_or(HUB_NAME_MAX);
        core::str::from_utf8(&self.0[..end]).unwrap()
    }
}

impl Serialize for HubName {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for HubName {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Name;
        impl serde::de::Visitor<'_> for Name {
            type Value = HubName;

            fn expecting(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str("a hub name")
            }

            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<HubName, E> {
                HubName::new(value).map_err(E::custom)
            }
        }
        deserializer.deserialize_str(Name)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct Settings {
    pub name: HubName,
    pub brightness: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            name: HubName::default(),
            brightness: BRIGHTNESS_DEFAULT,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum Setting {
    Name(HubName),
    Brightness(u8),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum PortState {
    #[default]
    Disabled,
    WaitingPower,
    Unattached,
    Debouncing,
    Starting,
    Ready,
    Contract,
    Discharging,
    Fault,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum Orientation {
    Cc1,
    Cc2,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum PortError {
    I2c {
        address: u8,
        operation: I2cOperation,
        failure: I2cFailure,
        exposed_channels: u8,
    },
    Isolated {
        channel: u8,
    },
    Adc,
    PortProtection {
        pins: PortFaults,
        converter_status: Option<u8>,
    },
    ConverterStatus {
        raw: u8,
    },
    ConverterMode {
        raw: u8,
        expected: u8,
        mask: u8,
    },
    ConverterCurrentLimitDisabled {
        raw: u8,
    },
    StageReadback {
        register: u8,
        raw: u16,
        expected: u16,
    },
    Voltage,
    DischargeTimeout,
    Protocol,
    PdTimeout,
}

impl PortError {
    pub fn text(&self) -> &'static str {
        match self {
            Self::I2c { .. } => "I2C error",
            Self::Isolated { .. } => "I2C isolated",
            Self::Adc => "ADC unavailable",
            Self::PortProtection { .. } => "Protection tripped",
            Self::ConverterStatus { .. } => "Converter fault",
            Self::ConverterMode { .. } => "Wrong converter mode",
            Self::ConverterCurrentLimitDisabled { .. } => "Current limit off",
            Self::StageReadback { .. } => "Register mismatch",
            Self::Voltage => "VBUS out of range",
            Self::DischargeTimeout => "Discharge timeout",
            Self::Protocol => "PD protocol error",
            Self::PdTimeout => "PD failed",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum I2cOperation {
    Read { register: u8 },
    Write { register: Option<u8> },
    Select { mask: u8 },
    DisplayWrite { control: u8 },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum I2cFailure {
    NoAcknowledge,
    ArbitrationLoss,
    TxNotEmpty(u16),
    OtherAbort(u32),
    InvalidTransfer,
    Timeout,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum PortAction {
    Enable,
    Disable,
    Dfu,
    Reboot,
    /// Carry the target's Apple Debug USB on its primary USB 2 pair.
    MapDebugUsb,
    UnmapDebugUsb,
}

/// Only a Mac's DFU connector lists the DFU USB action.
pub const DFU_USB: u16 = 0x0606;
/// Apple debug action that carries Debug USB (`05ac:1881`) on this port.
pub const DEBUG_USB: u16 = 0x4606;

impl PortAction {
    /// The Apple debug action ID a target must list to take this command.
    pub fn debug_action(self) -> Option<u16> {
        match self {
            Self::Enable | Self::Disable => None,
            Self::Dfu => Some(0x0106),
            Self::Reboot => Some(0x0105),
            Self::MapDebugUsb | Self::UnmapDebugUsb => Some(DEBUG_USB),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum CommandError {
    StaleAttachment,
    NotReady,
    Busy,
    Hardware,
    Transmission,
    Unsupported,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum CommandResult {
    #[default]
    Idle,
    Pending,
    Complete,
    /// GoodCRC confirms delivery of the PD frame. The target may still be changing mode.
    Acknowledged,
    /// No GoodCRC arrived. The target may have acted.
    Unconfirmed,
    Failed(CommandError),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct PortCommand {
    pub port: Port,
    pub generation: u32,
    pub id: u32,
    pub action: PortAction,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct Status {
    pub uptime_ms: u64,
    /// Wrapping counter for status changes other than continuous measurements.
    pub revision: u32,
    pub reset_reason: u32,
    pub watchdog_reason: u8,
    pub retained_update: bool,
    pub side_power_enabled: bool,
    pub shift_outputs_enabled: bool,
    /// Fault from the charging input protector.
    pub brick_input_fault: bool,
    /// Shared eFuse fault output. It can indicate current limiting or shutdown. Each port
    /// monitors its own VBUS.
    pub host_limiter_fault: bool,
    /// Assertions of that output seen in the 1 ms readings since boot.
    pub host_limiter_assertions: u32,
    /// Host power couldn't carry every device. At least one port is waiting for power or has
    /// just tried it again.
    pub host_power_short: bool,
    pub ports: [PortStatus; PORT_COUNT],
    /// Uncalibrated input bus voltage from the ADC divider.
    pub bus_mv: Option<u16>,
    pub thermistor_adc: [Option<u16>; 2],
    pub upstream_fusb_device_id: Option<u8>,
    pub upstream_cc: Option<[u8; 2]>,
    pub upstream_orientation: Option<Orientation>,
    pub upstream_error: Option<PortError>,
    /// Host CC current advertisement in mA. Zero means default USB power or no valid
    /// reading.
    pub host_allowance_ma: u16,
    pub host_limit_ma: u16,
    pub ch224_current_50ma: Option<u8>,
    pub brick_source_pdos: [u32; 7],
    pub brick_requested_mv: u16,
    pub charging_budget_mw: u32,
    pub i2c_timeouts: u32,
    pub i2c_recoveries: u32,
    pub i2c_isolated: u8,
    pub i2c_root_fault: bool,
    /// Number of ports the supply policy can power, including host-powered attachments.
    pub available_ports: u8,
    pub supply: Supply,
    pub button: Option<ButtonEvent>,
    pub restore_decision: Option<RestoreDecision>,
    pub host: Option<HostSession>,
    pub settings: Settings,
    /// No erased slots remain. Collection waits for idle target ports.
    pub settings_full: bool,
}

impl Status {
    /// Strip continuous measurements and timestamps for change detection.
    pub fn state(mut self) -> Self {
        self.uptime_ms = 0;
        self.revision = 0;
        self.bus_mv = None;
        self.thermistor_adc = [None; 2];
        self.upstream_cc = None;
        for port in &mut self.ports {
            port.vbus_mv = None;
        }
        self
    }

    pub fn allocated_mw(&self) -> u32 {
        self.ports.iter().map(|port| port.allocated_mw).sum()
    }

    pub fn restore_session(&self) -> Option<u32> {
        self.host
            .filter(|host| host.restore_ready)
            .map(|host| host.id)
    }

    pub fn light(&self, port: Port) -> Light {
        self.ports[port.index()].light(self.uptime_ms, self.host.is_some())
    }

    pub fn occupied_mask(&self) -> u8 {
        let mut mask = 0;
        for (i, port) in self.ports.iter().enumerate() {
            mask |= u8::from(port.occupied()) << i;
        }
        mask
    }

    pub fn gesture_mask(&self, gesture: Gesture) -> u8 {
        let mut mask = 0;
        for (i, port) in self.ports.iter().enumerate() {
            let offered = !port.operating()
                && match gesture {
                    Gesture::Dfu => port.offers(PortAction::Dfu),
                    Gesture::Reboot => port.offers(PortAction::Reboot),
                    Gesture::Restore => {
                        self.restore_session().is_some()
                            && match port.restore_access {
                                RestoreAccess::EnterDfu => port.offers(PortAction::Dfu),
                                _ => port.restore_target_seen(),
                            }
                    }
                };
            mask |= u8::from(offered) << i;
        }
        mask & self.ready_mask()
    }

    /// Stable powered attachments available for an operation.
    pub fn ready_mask(&self) -> u8 {
        let mut mask = self.held_mask();
        for (i, port) in self.ports.iter().enumerate() {
            if port.pd_transition || port.command_result == CommandResult::Pending {
                mask &= !(1 << i);
            }
        }
        mask
    }

    /// Include powered targets during PD renegotiation and pending commands so an erase arm
    /// survives both.
    pub fn held_mask(&self) -> u8 {
        if self.i2c_root_fault || self.brick_input_fault {
            return 0;
        }
        let mut mask = 0;
        for (i, port) in self.ports.iter().enumerate() {
            if matches!(port.state, PortState::Ready | PortState::Contract)
                && port.faults.is_none_or(|f| !f.cc)
                && port.error.is_none()
                && !port.restoring()
            {
                mask |= 1 << i;
            }
        }
        mask
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Malformed;

pub fn encode<'a, T: Serialize>(value: &T, buffer: &'a mut [u8]) -> Result<&'a [u8], Malformed> {
    let end = buffer.len().min(MAX_PACKET);
    match postcard::to_slice(value, &mut buffer[..end]) {
        Ok(data) => Ok(data),
        Err(_) => Err(Malformed),
    }
}

/// Decode exactly one message and reject trailing bytes.
pub fn decode<'a, T: Deserialize<'a>>(data: &'a [u8]) -> Result<T, Malformed> {
    match postcard::take_from_bytes(data) {
        Ok((value, [])) => Ok(value),
        _ => Err(Malformed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hub_names_fit_the_screen_and_validate_on_the_wire() {
        for text in ["", "A1708 #2", "abcdefghijklmnop"] {
            let name = HubName::new(text).unwrap();
            let mut buf = [0; MAX_PACKET];
            assert_eq!(
                decode::<HubName>(encode(&text, &mut buf).unwrap()),
                Ok(name)
            );
            assert_eq!(name.as_str(), text);
        }
        for text in [" abc", "abc ", "abc\t1", "Desk😺", "abcdefghijklmnopq"] {
            let mut buf = [0; MAX_PACKET];
            assert!(decode::<HubName>(encode(&text, &mut buf).unwrap()).is_err());
        }
    }

    #[test]
    fn physical_ports_reject_invalid_wire_values() {
        for port in Port::ALL {
            assert_eq!(Port::try_from(port.number()), Ok(port));
            assert_eq!(port.index() + 1, usize::from(port.number()));
        }
        for value in [0, 6, 255] {
            assert!(postcard::from_bytes::<Port>(&[value]).is_err());
        }
    }

    #[test]
    fn cleanup_failure_preserves_the_first_trip_and_sample() {
        let mut port = PortStatus::default();
        let trip = PortError::ConverterStatus { raw: 0x91 };
        let sample = FaultSample {
            uptime_ms: 1058,
            state: PortState::Contract,
            vbus_mv: Some(4398),
            ..FaultSample::default()
        };
        port.latch_fault(trip, sample);
        port.latch_fault(PortError::Isolated { channel: 2 }, FaultSample::default());
        assert_eq!(port.error, Some(trip));
        assert_eq!(port.fault_sample, Some(sample));
    }

    #[test]
    fn readings_alone_leave_the_state_unchanged() {
        let mut status = Status::default();
        let state = status.state();
        status.uptime_ms = 9;
        status.revision = 4;
        status.bus_mv = Some(1);
        status.thermistor_adc = [Some(2), None];
        status.upstream_cc = Some([1, 0]);
        status.ports[3].vbus_mv = Some(7);
        assert_eq!(status.state(), state);
        status.ports[3].generation = 1;
        assert_ne!(status.state(), state);
    }

    #[test]
    fn largest_status_fits_one_control_transfer() {
        let error = PortError::I2c {
            address: u8::MAX,
            operation: I2cOperation::Write {
                register: Some(u8::MAX),
            },
            failure: I2cFailure::OtherAbort(u32::MAX),
            exposed_channels: u8::MAX,
        };
        let contract = Some(FaultContract {
            millivolts: u16::MAX,
            operating_ma: u16::MAX,
            limit_ma: u16::MAX,
        });
        let status = Status {
            uptime_ms: u64::MAX,
            revision: u32::MAX,
            reset_reason: u32::MAX,
            watchdog_reason: u8::MAX,
            retained_update: true,
            side_power_enabled: true,
            shift_outputs_enabled: true,
            brick_input_fault: true,
            host_limiter_fault: true,
            host_limiter_assertions: u32::MAX,
            host_power_short: true,
            ports: [PortStatus {
                vbus_mv: Some(u16::MAX),
                vbus_ok: true,
                faults: Some(PortFaults {
                    power: true,
                    cc: true,
                }),
                fusb_device_id: Some(u8::MAX),
                enabled: true,
                generation: u32::MAX,
                attached_ms: u32::MAX,
                state: PortState::Contract,
                orientation: Some(Orientation::Cc2),
                error: Some(error),
                command_id: u32::MAX,
                command_result: CommandResult::Failed(CommandError::Transmission),
                supply: Supply::Brick,
                pd_source_pdos: [u32::MAX; 4],
                pd_request: Some(u32::MAX),
                allocated_mw: u32::MAX,
                contract_mv: u16::MAX,
                contract_ma: u16::MAX,
                pd_transition: true,
                demand: Demand::Shortfall,
                fault_sample: Some(FaultSample {
                    state: PortState::Contract,
                    vbus_mv: Some(u16::MAX),
                    uptime_ms: u64::MAX,
                    faults: Some(PortFaults {
                        power: true,
                        cc: true,
                    }),
                    contract,
                    target: contract,
                }),
                recoveries: u16::MAX,
                pd_write_retries: u16::MAX,
                hard_resets_sent: u16::MAX,
                hard_resets_received: u16::MAX,
                requests_rejected: u16::MAX,
                debug_actions: DebugActions::Listed([u16::MAX; MAX_ACTIONS]),
                link: Some(Link::Usb3),
                restore: Some(RestoreStatus {
                    ecid: u64::MAX,
                    phase: RestorePhase::Failed,
                    progress: 100,
                }),
                restore_access: RestoreAccess::InDfu,
                observed: Some(Observed {
                    usb: Usb::Apple(AppleMode::KisDfu),
                    ecid: Some(u64::MAX),
                }),
                ecid: Some(u64::MAX),
                request: Some(Request {
                    action: PortAction::Reboot,
                    at_ms: u64::MAX,
                }),
                fetch: Some(u8::MAX),
            }; PORT_COUNT],
            bus_mv: Some(u16::MAX),
            thermistor_adc: [Some(u16::MAX); 2],
            upstream_fusb_device_id: Some(u8::MAX),
            upstream_cc: Some([u8::MAX; 2]),
            upstream_orientation: Some(Orientation::Cc2),
            upstream_error: Some(error),
            host_allowance_ma: u16::MAX,
            host_limit_ma: u16::MAX,
            ch224_current_50ma: Some(u8::MAX),
            brick_source_pdos: [u32::MAX; 7],
            brick_requested_mv: u16::MAX,
            charging_budget_mw: u32::MAX,
            i2c_timeouts: u32::MAX,
            i2c_recoveries: u32::MAX,
            i2c_isolated: u8::MAX,
            i2c_root_fault: true,
            available_ports: u8::MAX,
            supply: Supply::Brick,
            button: Some(ButtonEvent {
                id: u32::MAX,
                session: Some(u32::MAX),
                gesture: Gesture::Restore,
                ports: 31,
                generations: [u32::MAX; PORT_COUNT],
            }),
            restore_decision: Some(RestoreDecision::Confirmed(RestoreArm {
                session: u32::MAX,
                id: u32::MAX,
                ports: 31,
                generations: [u32::MAX; PORT_COUNT],
                expires: u64::MAX,
            })),
            host: Some(HostSession {
                id: u32::MAX,
                restore_ready: true,
                internet_sharing: true,
                restore_remaining_secs: Some(u32::MAX),
            }),
            settings: Settings {
                name: HubName::new("ABCDEFGHIJKLMNOP").unwrap(),
                brightness: u8::MAX,
            },
            settings_full: true,
        };
        let mut buffer = [0; MAX_PACKET];
        let packet = encode(&status, &mut buffer).unwrap();
        assert_eq!(decode::<Status>(packet), Ok(status));
        for end in 0..packet.len() {
            assert!(decode::<Status>(&packet[..end]).is_err());
        }
    }

    #[test]
    fn largest_host_report_fits_one_control_transfer() {
        let report = HostReport {
            session: HostSession {
                id: u32::MAX,
                restore_ready: true,
                internet_sharing: true,
                restore_remaining_secs: Some(u32::MAX),
            },
            ports: [Some(PortReport {
                generation: u32::MAX,
                restore_access: RestoreAccess::InDfu,
                observed: Observed {
                    usb: Usb::Apple(AppleMode::KisDfu),
                    ecid: Some(u64::MAX),
                },
                restore: Some(RestoreStatus {
                    ecid: u64::MAX,
                    phase: RestorePhase::Running,
                    progress: 100,
                }),
                fetch: Some(100),
            }); PORT_COUNT],
        };
        let mut buffer = [0; MAX_PACKET];
        assert_eq!(decode(encode(&report, &mut buffer).unwrap()), Ok(report));
    }

    #[test]
    fn an_arm_holds_through_a_renegotiation_and_ends_with_its_attachment() {
        let mut status = Status::default();
        let port = &mut status.ports[2];
        port.state = PortState::Contract;
        port.generation = 13;
        port.restore_access = RestoreAccess::InDfu;
        port.ecid = Some(42);
        port.observed = Some(Observed {
            usb: Usb::Apple(AppleMode::Dfu),
            ecid: Some(42),
        });
        let arm = RestoreArm {
            session: 7,
            id: 1,
            ports: 1 << 2,
            generations: [0, 0, 13, 0, 0],
            expires: 20_000,
        };
        assert!(arm.prepared(&status));
        // A target can renegotiate PD shortly after entering DFU. Its erase arm still
        // applies.
        status.ports[2].pd_transition = true;
        status.ports[2].state = PortState::Ready;
        status.ports[2].command_result = CommandResult::Pending;
        assert_eq!(status.ready_mask() & (1 << 2), 0);
        assert!(arm.prepared(&status));
        let mut moved = status;
        moved.ports[2].generation = 14;
        // The power pin can pulse without a fault.
        status.ports[2].faults = Some(PortFaults {
            power: true,
            cc: false,
        });
        assert!(arm.prepared(&status));
        let mut fault = status;
        fault.ports[2].error = Some(PortError::Voltage);
        let mut cc_fault = status;
        cc_fault.ports[2].faults = Some(PortFaults {
            power: false,
            cc: true,
        });
        let mut gone = status;
        gone.ports[2].state = PortState::Discharging;
        let mut left = status;
        left.ports[2].observed = Some(Observed {
            usb: Usb::Apple(AppleMode::Booted),
            ecid: Some(42),
        });
        for changed in [moved, fault, cc_fault, gone, left] {
            assert!(!arm.prepared(&changed));
            assert_eq!(arm.changed(&changed), Some(Port::ALL[2]));
        }
    }

    #[test]
    fn gestures_reach_only_targets_that_list_their_action() {
        let listed = |ids: &[u16]| {
            let mut list = [0; MAX_ACTIONS];
            list[..ids.len()].copy_from_slice(ids);
            PortStatus {
                state: PortState::Contract,
                debug_actions: DebugActions::Listed(list),
                ..PortStatus::default()
            }
        };
        let mut status = Status::default();
        status.ports[0] = listed(&[0x4606, 0x0606, 0x0106, 0x0105]);
        status.ports[1] = listed(&[0x0302, 0x0501]);
        status.ports[2] = listed(&[0x4606, 0x0106, 0x0105]);
        status.ports[3] = PortStatus {
            debug_actions: DebugActions::Silent,
            ..listed(&[])
        };
        status.ports[4] = PortStatus {
            state: PortState::Ready,
            ..listed(&[0x0106, 0x0105])
        };
        status.ports[0].restore_access = RestoreAccess::EnterDfu;
        // A USB-only target entered DFU manually.
        status.ports[4].restore_access = RestoreAccess::InDfu;
        status.ports[4].observed = Some(Observed {
            usb: Usb::Apple(AppleMode::Dfu),
            ecid: Some(42),
        });
        status.ports[4].ecid = Some(42);
        assert_eq!(status.ready_mask(), 0b11111);
        assert_eq!(status.gesture_mask(Gesture::Dfu), 0b00001);
        assert_eq!(status.gesture_mask(Gesture::Reboot), 0b00101);
        assert_eq!(status.gesture_mask(Gesture::Restore), 0);
        status.host = Some(HostSession {
            id: 1,
            restore_ready: false,
            internet_sharing: false,
            restore_remaining_secs: None,
        });
        assert_eq!(status.gesture_mask(Gesture::Restore), 0);
        status.host = Some(HostSession {
            id: 1,
            restore_ready: true,
            internet_sharing: false,
            restore_remaining_secs: None,
        });
        assert_eq!(status.gesture_mask(Gesture::Restore), 0b10001);
        assert!(!status.ports[0].offers(PortAction::Enable));
        assert!(status.ports[0].offers(PortAction::MapDebugUsb));
        assert!(status.ports[2].offers(PortAction::UnmapDebugUsb));
        assert!(!status.ports[1].offers(PortAction::MapDebugUsb));
        let job = |phase| {
            Some(RestoreStatus {
                ecid: 42,
                phase,
                progress: 0,
            })
        };
        status.ports[4].restore = job(RestorePhase::Preparing);
        assert_eq!(status.ready_mask(), 0b11111);
        assert_eq!(status.gesture_mask(Gesture::Restore), 0b00001);
        status.ports[4].restore = job(RestorePhase::Running);
        assert_eq!(status.ready_mask(), 0b01111);
        status.ports[4].restore = None;
        status.ports[0].pd_transition = true;
        assert_eq!(status.gesture_mask(Gesture::Dfu), 0);
        assert!(status.ports[2].dfu_on_another_port());
        assert!(!status.ports[0].dfu_on_another_port());
        assert!(!status.ports[1].dfu_on_another_port());
        assert!(!status.ports[3].dfu_on_another_port());
        status.ports[1] = listed(&[0x0105, 0x0303, 0x0803, 0x0809, 0x0103]);
        assert!(status.ports[1].dfu_on_another_port());
    }

    #[test]
    fn a_running_or_recovery_target_restores_through_recovery() {
        let seen = |usb, ecid| {
            Some(Observed {
                usb: Usb::Apple(usb),
                ecid: Some(ecid),
            })
        };
        let mut status = Status {
            host: Some(HostSession {
                id: 1,
                restore_ready: true,
                internet_sharing: false,
                restore_remaining_secs: None,
            }),
            ..Status::default()
        };
        // A Lightning iPad can negotiate a contract through its cable without answering
        // Apple debug.
        status.ports[0] = PortStatus {
            state: PortState::Contract,
            debug_actions: DebugActions::Silent,
            restore_access: RestoreAccess::EnterRecovery,
            observed: seen(AppleMode::Booted, 42),
            ecid: Some(42),
            ..PortStatus::default()
        };
        assert_eq!(status.gesture_mask(Gesture::Restore), 1);
        assert!(!status.ports[0].in_restorable_mode());
        status.ports[0].observed = seen(AppleMode::Booted, 7);
        assert_eq!(status.gesture_mask(Gesture::Restore), 0);
        status.ports[0].restore_access = RestoreAccess::InRecovery;
        status.ports[0].observed = seen(AppleMode::Recovery, 42);
        assert_eq!(status.gesture_mask(Gesture::Restore), 1);
        assert!(status.ports[0].in_restorable_mode());
        status.ports[0].restore_access = RestoreAccess::EnterRecovery;
        assert_eq!(status.gesture_mask(Gesture::Restore), 0);
    }

    #[test]
    fn info_keeps_its_layout_and_skips_fields_added_later() {
        let info = Info {
            protocol: 0x1234,
            firmware: [0, 1, 0],
            build: Build([0xab; 20]),
            debug_assertions: false,
            name: HubName::new("Desk").unwrap(),
        };
        let mut buffer = [0; MAX_PACKET];
        let length = encode(&info, &mut buffer).unwrap().len();
        let mut expected = [0xab; 31];
        expected[..5].copy_from_slice(&[0xb4, 0x24, 0, 1, 0]);
        expected[25..].copy_from_slice(&[0, 4, b'D', b'e', b's', b'k']);
        assert_eq!(&buffer[..length], &expected);
        buffer[length] = 7;
        assert_eq!(Info::decode(&buffer[..length + 1]), Ok(info));
        assert_eq!(decode::<Info>(&buffer[..length + 1]), Err(Malformed));
        assert_eq!(Info::decode(&buffer[..length - 1]), Err(Malformed));
        let mut text = Text([0; 32], 0);
        core::fmt::write(&mut text, format_args!("{}", info.build)).unwrap();
        assert_eq!(&text.0[..text.1], b"abababab");
    }

    #[test]
    fn a_log_reply_keeps_its_layout() {
        let header = LogHeader {
            boot: 0x0403_0201,
            oldest: 0x0c0b_0a09_0807_0605,
            start: 0x1413_1211_100f_0e0d,
            uptime_us: 0x1c1b_1a19_1817_1615,
        };
        let mut reply = [0; LogHeader::BYTES + 8];
        reply[..LogHeader::BYTES].copy_from_slice(&header.encode());
        reply[LogHeader::BYTES..].copy_from_slice(b"1 I one\n");
        for (index, byte) in reply[..LogHeader::BYTES].iter().enumerate() {
            assert_eq!(usize::from(*byte), index + 1);
        }
        assert_eq!(LogHeader::decode(&reply), Ok((header, &b"1 I one\n"[..])));
        assert_eq!(
            LogHeader::decode(&reply[..LogHeader::BYTES]),
            Ok((header, &[][..]))
        );
        assert_eq!(
            LogHeader::decode(&reply[..LogHeader::BYTES - 1]),
            Err(Malformed)
        );
        for level in [LogLevel::Error, LogLevel::Warning, LogLevel::Info] {
            let mut text = [0; 4];
            let letter = level.letter().encode_utf8(&mut text);
            assert_eq!(LogLevel::read(letter), Some(level));
        }
        assert_eq!(LogLevel::read("D"), None);
    }

    struct Text([u8; 32], usize);

    impl core::fmt::Write for Text {
        fn write_str(&mut self, text: &str) -> core::fmt::Result {
            self.0[self.1..self.1 + text.len()].copy_from_slice(text.as_bytes());
            self.1 += text.len();
            Ok(())
        }
    }
}
