#![no_std]

//! USB management messages shared by the host and RP2354.

mod display;

pub use display::{HostRp, Milli, PortMask, Reading};

use postcard_schema::{
    Schema,
    key::Key,
    schema::{DataModelType, NamedType},
};
use serde::{Deserialize, Serialize};

pub const PORT_COUNT: usize = 5;
/// Bump for a semantic change the schema cannot express, such as a change of units.
const REVISION: &str = "iasis/3";
/// Hash of the versioned message schemas and REVISION.
pub const VERSION: u16 = {
    let key = Key::for_path::<Messages>(REVISION).to_bytes();
    u16::from_le_bytes([
        key[0] ^ key[2] ^ key[4] ^ key[6],
        key[1] ^ key[3] ^ key[5] ^ key[7],
    ])
};
type Messages = (
    (Status, Timeline<&'static [PowerSample]>),
    HostReport,
    HostControl,
    PortCommand,
    Setting,
    (PolicyChange, PresetChange),
);
/// Fits a full timeline with a current scan on every sample.
pub const MAX_PACKET: usize = 3072;
pub const INTERFACE: u8 = 0;
pub const GET_INFO: u8 = 1;
pub const GET_STATUS: u8 = 2;
pub const ENTER_BOOTLOADER: u8 = 3;
pub const PORT_COMMAND: u8 = 4;
pub const HOST_REPORT: u8 = 6;
pub const HOST_CONTROL: u8 = 7;
pub const SETTINGS: u8 = 8;
/// OUT applies a change. After a stall, IN reports the rejected change and reason.
pub const POWER_POLICY: u8 = 10;
pub const GET_TIMELINE: u8 = 11;
pub const PRESETS: u8 = 12;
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
pub const LABEL_MAX: usize = 16;
pub const PRESET_COUNT: usize = 4;
pub const BRIGHTNESS_DEFAULT: u8 = 50;
pub const BRIGHTNESS_MIN: u8 = 10;
pub const BRIGHTNESS_MAX: u8 = 100;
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

/// Opaque hardware ID. Hosts must be able to read IDs they don't recognise.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
#[serde(transparent)]
pub struct HardwareId(pub u16);

impl HardwareId {
    /// First pair of ECC rows on the RP2354's first user OTP page.
    pub const OTP_ROW: u16 = 0x0c0;

    pub fn from_otp([id, check]: [u16; 2]) -> Option<Self> {
        (id != 0 && id != u16::MAX && check == !id).then_some(Self(id))
    }

    /// Bit in the IasisOS binary info hardware mask.
    pub const fn bit(self) -> u32 {
        if self.0 == 0 || self.0 > 32 {
            0
        } else {
            1 << (self.0 - 1)
        }
    }

    pub const V1_0_0: Self = Self(0x0001);
}

/// Append new fields at the end. [`Info::decode`] reads the known prefix when
/// a hub runs a newer firmware version.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct Info {
    pub protocol: u16,
    pub firmware: [u16; 3],
    pub build: Build,
    pub debug_assertions: bool,
    pub name: Label,
    pub hardware: HardwareId,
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

/// The hub's most recent [`PowerSample`]s, oldest first. The hub sends a slice and hosts decode
/// a `Vec`, which have the same encoding.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct Timeline<S> {
    /// The [`LogHeader::boot`] of this run. Compare sample times only within one boot.
    pub boot: u32,
    pub samples: S,
}

/// One scan of the port current monitors. The channels convert in turn, starting at `ms`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct CurrentSample {
    /// Hub uptime in milliseconds.
    pub ms: u64,
    /// Signed shunt current in µA, positive toward the target connector.
    pub ua: [Option<i32>; PORT_COUNT],
}

/// Every port at one moment, in connector order.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct PowerSample {
    /// Hub uptime in milliseconds.
    pub ms: u64,
    /// One VBUS conversion from the connector's uncalibrated divider, not an average.
    pub mv: [Option<u16>; PORT_COUNT],
    /// What [`PortStatus::power`] allowed.
    pub power: [Option<PortPower>; PORT_COUNT],
    /// A current scan that completed since the previous sample.
    pub current: Option<CurrentSample>,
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

/// What asking the cable's marker for its identity found.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum CableMarker {
    /// No Ra, so nothing to power or ask.
    Absent,
    Silent,
    /// It answered without an identity.
    Unidentified,
    /// ID Header, Cert Stat, Product and Cable VDOs.
    Identity([u32; 4]),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct PortStatus {
    /// VBUS estimated from the connector's uncalibrated divider.
    pub vbus_mv: Option<u16>,
    /// Connector voltage is within the window for the active supply and contract.
    pub vbus_ok: bool,
    /// Signed shunt current in µA, positive toward the target connector.
    pub current_ua: Option<i32>,
    /// Connector voltage from the current monitor, converted in the same set as the current.
    pub monitor_mv: Option<u16>,
    /// Fault pins as last read. `power` can pulse without a fault.
    pub faults: Option<PortFaults>,
    pub fusb_device_id: Option<u8>,
    pub enabled: bool,
    /// Identifies the current attachment. It starts at a random value at boot, so a
    /// generation read before a hub restart doesn't match a later attachment.
    pub generation: u32,
    /// Hub uptime when this attachment began, in milliseconds modulo 2^32.
    pub attached_ms: u32,
    pub state: PortState,
    pub orientation: Option<Orientation>,
    pub error: Option<PortError>,
    pub command_id: u32,
    pub command_generation: u32,
    pub command_result: CommandResult,
    pub supply: Supply,
    pub operation: Option<OperationStatus>,
    /// The cable, once the port has asked about it.
    pub cable: Option<CableMarker>,
    pub pd_source_pdos: [u32; 4],
    pub pd_request: Option<u32>,
    /// What the device says it can take, once asked.
    pub pd_sink_pdos: [u32; 7],
    /// The device's ID Header, Cert Stat and Product VDOs, once asked.
    pub pd_identity: Option<[u32; 3]>,
    /// Reservation for the allocator, including outstanding offers and funded starts.
    pub reserved_mw: u32,
    pub power_policy: PowerPolicy,
    /// What the sink can draw at 5 V from the external supply while it has no PD contract.
    /// Otherwise 0.
    pub type_c_ma: u16,
    /// The PD contract, or the setpoint in effect while supplying.
    pub contract_mv: u16,
    pub contract_ma: u16,
    pub pd_transition: bool,
    pub fault_sample: Option<FaultSample>,
    /// Faults that ended an attachment since boot, including latched faults.
    pub recoveries: u16,
    /// PD frames retransmitted after a busy controller refused a FIFO write.
    pub pd_write_retries: u16,
    pub hard_resets_sent: u16,
    pub hard_resets_received: u16,
    pub requests_rejected: u16,
    pub debug_actions: DebugActions,
    /// Last reported Debug USB mapping on the primary data pins of this attachment.
    pub debug_usb_mapped: Option<bool>,
    /// Downstream link speed. None means the hub could not be read.
    pub link: Option<Link>,
    /// USB enumeration reported by the current host for this attachment.
    pub observed: Option<Observed>,
    pub restore_access: RestoreAccess,
    /// Last known target ECID on this attachment. Retained through host disconnect and USB
    /// re-enumeration.
    pub ecid: Option<u64>,
    /// Last DFU or restart awaiting observation or expiry.
    pub request: Option<Request>,
    /// Image download progress in percent while the host is fetching it.
    pub fetch: Option<u8>,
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

/// DFU or restart sent over PD. Only USB enumeration can confirm the target's mode.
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
    Cyan,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct Light {
    pub hue: Hue,
    pub pulse: bool,
    /// Dim while waiting for power, independently of button selection.
    pub dim: bool,
}

pub const IDENTIFY_MS: u32 = 3000;

/// The power available at the connector.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct PortPower {
    pub agreement: PowerAgreement,
    pub millivolts: u16,
    pub milliamps: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum PowerAgreement {
    /// A negotiated USB Power Delivery contract.
    Pd,
    /// The current the port advertises at 5 V to a device without a contract.
    TypeC,
    /// A setpoint nothing negotiated.
    Supply,
}

impl PortPower {
    /// Available at the connector.
    pub fn milliwatts(self) -> u32 {
        u32::from(self.millivolts) * u32::from(self.milliamps) / 1000
    }
}

impl PortStatus {
    /// Only the external supply funds port power. Host-powered PD can still carry Apple commands.
    pub fn power(&self) -> Option<PortPower> {
        if self.supply != Supply::External || !self.occupied() {
            return None;
        }
        if self.contract_mv > 0 {
            return Some(PortPower {
                agreement: if self.state == PortState::Supplying {
                    PowerAgreement::Supply
                } else {
                    PowerAgreement::Pd
                },
                millivolts: self.contract_mv,
                milliamps: self.contract_ma,
            });
        }
        (self.type_c_ma > 0).then_some(PortPower {
            agreement: PowerAgreement::TypeC,
            millivolts: 5000,
            milliamps: self.type_c_ma,
        })
    }

    pub fn next_command_id(&self) -> u32 {
        self.command_id.wrapping_add(1).max(1)
    }

    pub fn attachment_result(&self) -> CommandResult {
        if self.command_generation == self.generation {
            self.command_result
        } else {
            CommandResult::Idle
        }
    }

    fn supports_restore(&self) -> bool {
        match self.restore_access {
            RestoreAccess::EnterDfu => self.offers(PortAction::Dfu),
            _ => self.restore_target_seen(),
        }
    }

    /// Capabilities of this attachment persist while a live PD contract changes.
    pub fn operable(&self, restore_ready: bool) -> bool {
        self.offers(PortAction::Dfu)
            || self.offers(PortAction::Restart)
            || (restore_ready && self.supports_restore())
    }

    pub fn mode_request(&self) -> Option<Request> {
        self.request.filter(|request| {
            request.action != PortAction::Dfu || !self.observed.is_some_and(|seen| seen.dfu())
        })
    }

    pub fn light(&self, now: u64, restore_ready: bool) -> Light {
        let light = |hue, pulse| Light {
            hue,
            pulse,
            dim: false,
        };
        if self.error.is_some() || self.state == PortState::Fault {
            return light(Hue::Red, false);
        }
        if self.state == PortState::Supplying {
            return light(Hue::Cyan, false);
        }
        if !self.occupied() {
            return light(Hue::Off, false);
        }
        if self.operating() && !self.live_operation() {
            return light(Hue::Purple, false);
        }
        if self.state == PortState::WaitingPower {
            return Light {
                hue: Hue::Amber,
                pulse: false,
                dim: true,
            };
        }
        let ready = matches!(self.state, PortState::Ready | PortState::Contract);
        if ready
            && !self.operating()
            && self
                .mode_request()
                .is_some_and(|request| request.pending(now))
        {
            return light(Hue::White, true);
        }
        if self
            .operation
            .is_some_and(|job| job.phase.needs_attention())
        {
            return light(Hue::Amber, true);
        }
        if self.operating() {
            return light(Hue::Purple, true);
        }
        if ready && self.operable(restore_ready) {
            return light(Hue::Green, false);
        }
        light(Hue::White, false)
    }

    /// Include a disconnected port while its fault remains latched.
    pub fn occupied(&self) -> bool {
        self.error.is_some()
            || match self.state {
                PortState::Disabled | PortState::Unattached => false,
                PortState::WaitingPower | PortState::Discharging => {
                    self.orientation.is_some() || self.power_policy.setpoint().is_some()
                }
                _ => true,
            }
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

    /// This port lists DFU or restart but cannot carry the target's DFU USB.
    pub fn dfu_on_another_port(&self) -> bool {
        match self.debug_actions {
            DebugActions::Listed(list) => {
                !list.contains(&DFU_USB)
                    && [PortAction::Dfu, PortAction::Restart]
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

    /// The last reported job still owns the port, including while the host is away.
    pub fn operating(&self) -> bool {
        self.operation.is_some_and(|job| job.phase.active())
    }

    /// A current report includes an observation even while USB is absent during a restart.
    /// The target's USB mode alone cannot tell us whether a restore is running.
    pub fn live_operation(&self) -> bool {
        self.observed.is_some() && self.operating()
    }

    /// During a restore, the port keeps its supply path and refuses DFU and restart.
    pub fn restoring(&self) -> bool {
        self.operation
            .is_some_and(|job| job.phase == OperationPhase::Running)
    }

    pub fn can_switch(&self, now_ms: u64) -> bool {
        !self.operating()
            && self.command_result != CommandResult::Pending
            && self.request.is_none_or(|r| !r.pending(now_ms))
    }

    /// A manual supply can cycle without a USB attachment.
    pub fn cycle_ready(&self) -> bool {
        self.enabled
            && !self.pd_transition
            && (self.powered_attachment()
                || (self.state == PortState::Supplying
                    && self.power_policy.setpoint().is_some()
                    && self.error.is_none()))
    }

    pub fn powered_attachment(&self) -> bool {
        matches!(self.state, PortState::Ready | PortState::Contract)
            && self.faults.is_none_or(|f| !f.cc)
            && self.error.is_none()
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
    Restart,
    Restore,
}

impl Gesture {
    pub const ALL: [Self; 3] = [Self::Dfu, Self::Restart, Self::Restore];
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
pub struct RestoreSelection {
    pub session: u32,
    /// ID of the Restore button event that requested identification.
    pub request: u32,
    /// Identified device ECIDs. Zero marks an unused slot.
    pub ecids: [u64; PORT_COUNT],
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
    pub operation: Option<OperationStatus>,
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
    Identified(RestoreSelection),
    End(u32),
}

/// What a job was asked to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Restore,
    Revive,
    AdvanceSetup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Restore,
    Revive,
    CheckSetup,
    SetRegion,
    Activate,
    RequestEnrollment,
}

impl StepKind {
    pub fn operation(self) -> JobKind {
        match self {
            Self::Restore => JobKind::Restore,
            Self::Revive => JobKind::Revive,
            Self::CheckSetup | Self::SetRegion | Self::Activate | Self::RequestEnrollment => {
                JobKind::AdvanceSetup
            }
        }
    }

    /// The steps of Advance Setup. Enrollment is optional.
    pub const SETUP: [Self; 3] = [Self::SetRegion, Self::Activate, Self::RequestEnrollment];
}

/// Only installation preparation and execution need power protection.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum OperationPhase {
    Preflight,
    Preparing,
    Running,
    Restarting,
    Setup(StepKind),
    Trust,
    Unlock,
    Complete,
    /// A confirmed Mac erase requested shutdown. Keep power off on the next CC break.
    ShuttingDown,
    EraseFailed,
    NotStarted,
    Failed(StepKind),
    Unconfirmed(StepKind),
    OnDevice(StepKind),
}

impl OperationPhase {
    pub fn succeeded(self) -> bool {
        matches!(self, Self::Complete | Self::ShuttingDown)
    }

    pub fn needs_attention(self) -> bool {
        matches!(
            self,
            Self::Trust
                | Self::Unlock
                | Self::OnDevice(_)
                | Self::NotStarted
                | Self::EraseFailed
                | Self::Failed(_)
                | Self::Unconfirmed(_)
        )
    }

    pub fn active(self) -> bool {
        !matches!(
            self,
            Self::Complete
                | Self::ShuttingDown
                | Self::NotStarted
                | Self::EraseFailed
                | Self::Failed(_)
                | Self::Unconfirmed(_)
                | Self::OnDevice(_)
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct OperationStatus {
    pub ecid: u64,
    pub kind: JobKind,
    pub phase: OperationPhase,
    /// Installation percentage. Only a completed operation reports 100.
    pub progress: u8,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum Supply {
    #[default]
    Off,
    HostPresence,
    External,
}

/// A hub name or port label that fits the screen. An empty label clears the setting.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Label([u8; LABEL_MAX]);

impl Schema for Label {
    const SCHEMA: &'static NamedType = &NamedType {
        name: "Label",
        ty: &DataModelType::String,
    };
}

impl Label {
    pub fn new(name: &str) -> Result<Self, &'static str> {
        if name.len() > LABEL_MAX
            || name.starts_with(' ')
            || name.ends_with(' ')
            || !name.bytes().all(|b| (b' '..=b'~').contains(&b))
        {
            return Err(
                "use up to 16 printable ASCII characters without leading or trailing spaces",
            );
        }
        let mut bytes = [0; LABEL_MAX];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        Ok(Self(bytes))
    }

    pub fn as_str(&self) -> &str {
        let end = self.0.iter().position(|&b| b == 0).unwrap_or(LABEL_MAX);
        core::str::from_utf8(&self.0[..end]).unwrap()
    }
}

impl Serialize for Label {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Label {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Name;
        impl serde::de::Visitor<'_> for Name {
            type Value = Label;

            fn expecting(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str("a hub name or port label")
            }

            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Label, E> {
                Label::new(value).map_err(E::custom)
            }
        }
        deserializer.deserialize_str(Name)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct Settings {
    pub name: Label,
    pub port_labels: [Label; PORT_COUNT],
    pub brightness: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            name: Label::default(),
            port_labels: Default::default(),
            brightness: BRIGHTNESS_DEFAULT,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum Setting {
    Name(Label),
    PortLabel(Port, Label),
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
    /// Driven by [`PowerPolicy::Supply`].
    Supplying,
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
    /// The charging output collapsed, so its switch stays open.
    Short,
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
            Self::Short => "Short circuit",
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

/// How a port gets its power. `Priority` and `Limit` are nominal watts at the connector, and
/// the sink still chooses its contract.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum PowerPolicy {
    #[default]
    Automatic,
    Priority(u8),
    Limit(u8),
    /// Drive the connector as a bench supply, whatever is on it. USB-C and PD are off.
    Supply(Setpoint),
}

/// The converter's exact voltage and current limit.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct Setpoint {
    pub millivolts: u16,
    pub milliamps: u16,
}

impl Setpoint {
    /// The output switch can need 3.9 V to turn on.
    pub const MILLIVOLTS: core::ops::RangeInclusive<u16> = 4200..=20_000;
    pub const STEP_MV: u16 = 20;
    pub const MILLIAMPS: core::ops::RangeInclusive<u16> = 50..=4000;
    pub const STEP_MA: u16 = 50;

    fn valid(self) -> bool {
        Self::MILLIVOLTS.contains(&self.millivolts)
            && Self::MILLIAMPS.contains(&self.milliamps)
            && self.millivolts.is_multiple_of(Self::STEP_MV)
            && self.milliamps.is_multiple_of(Self::STEP_MA)
    }
}

/// The new policy of each port it changes, applied together or refused as a whole.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct PolicyChange(pub [Option<PowerPolicy>; PORT_COUNT]);

/// Every port's policy under a name.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct Preset {
    pub name: Label,
    pub policies: [PowerPolicy; PORT_COUNT],
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct Presets {
    pub slots: [Option<Preset>; PRESET_COUNT],
    /// The slot whose policies the hub starts with, before any host connects.
    pub boot: Option<u8>,
}

impl Presets {
    pub fn slot(&self, name: &str) -> Option<usize> {
        let named = |slot: &Option<Preset>| slot.is_some_and(|preset| preset.name.as_str() == name);
        self.slots.iter().position(named)
    }

    pub fn at_boot(&self) -> Option<Preset> {
        *self.slots.get(usize::from(self.boot?))?
    }

    /// The presets after a change, if they allow it. Names are unique and never empty.
    pub fn changed(mut self, change: PresetChange) -> Option<Self> {
        match change {
            PresetChange::Save(slot, preset) => {
                let name = preset.name.as_str();
                let taken = self
                    .slot(name)
                    .is_some_and(|other| other != usize::from(slot));
                if name.is_empty() || taken || !preset.policies.iter().all(|policy| policy.valid())
                {
                    return None;
                }
                *self.slots.get_mut(usize::from(slot))? = Some(preset);
            }
            PresetChange::Remove(slot) => {
                self.slots.get_mut(usize::from(slot))?.take()?;
                if self.boot == Some(slot) {
                    self.boot = None;
                }
            }
            PresetChange::Boot(slot) => {
                if let Some(slot) = slot {
                    (*self.slots.get(usize::from(slot))?)?;
                }
                self.boot = slot;
            }
        }
        Some(self)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum PresetChange {
    /// Fill a slot or replace what it holds, which is also how a preset is renamed.
    Save(u8, Preset),
    Remove(u8),
    Boot(Option<u8>),
}

impl PowerPolicy {
    pub const WATTS: core::ops::RangeInclusive<u8> = 5..=80;

    pub fn valid(self) -> bool {
        match self {
            Self::Automatic => true,
            Self::Limit(w) | Self::Priority(w) => Self::WATTS.contains(&w),
            Self::Supply(setpoint) => setpoint.valid(),
        }
    }

    pub fn setpoint(self) -> Option<Setpoint> {
        match self {
            Self::Supply(setpoint) => Some(setpoint),
            _ => None,
        }
    }
}

impl core::fmt::Display for PowerPolicy {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Automatic => f.write_str("Automatic"),
            Self::Priority(w) => write!(f, "Priority {w}W"),
            Self::Limit(w) => write!(f, "Limit {w}W"),
            Self::Supply(Setpoint {
                millivolts,
                milliamps,
            }) => write!(
                f,
                "Supply {}V {}A",
                Milli((*millivolts).into()),
                Milli((*milliamps).into())
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum PortAction {
    /// The exact output the operator chose. None expects normal USB power.
    Enable(Option<Setpoint>),
    Disable,
    PowerCycle,
    Dfu,
    Restart,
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
            Self::Enable(_) | Self::Disable | Self::PowerCycle => None,
            Self::Dfu => Some(0x0106),
            Self::Restart => Some(0x0105),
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
    Mapping,
    StalePolicy,
    NeedsExternalPower,
    VoltageUnavailable,
    InsufficientPower,
    /// No output has changed. Retry while peers negotiate lower offers.
    ReallocatingPower,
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

/// What a thermistor sits beside.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub enum ThermistorLocation {
    /// The output switches for ports 1 and 2.
    #[default]
    Ports1And2Switches,
    CoreRegulator,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct Thermistor {
    pub location: ThermistorLocation,
    /// Millidegrees Celsius.
    pub mc: Option<i32>,
}

/// Readings from the supply monitors. Signed currents are in µA, positive into an inlet or
/// toward the load on an output.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Schema)]
pub struct PowerMonitors {
    pub brick_input_ua: Option<i32>,
    pub brick_input_mv: Option<u32>,
    pub host_input_ua: Option<i32>,
    pub host_input_mv: Option<u32>,
    /// The external supply's feed to the shared 5 V rail.
    pub brick_logic_ua: Option<i32>,
    pub side_power_ua: Option<i32>,
    pub brick_die_mc: Option<i32>,
    pub host_die_mc: Option<i32>,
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
    /// Fault from the power input protector.
    pub input_fault: bool,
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
    pub thermistors: [Thermistor; 2],
    /// Uncalibrated RP2354 die temperature in millidegrees Celsius.
    pub rp_die_mc: Option<i32>,
    /// Present when the monitor bus is fitted, including while individual readings fail.
    pub power_monitors: Option<PowerMonitors>,
    pub upstream_fusb_device_id: Option<u8>,
    pub upstream_cc: Option<[u8; 2]>,
    pub upstream_orientation: Option<Orientation>,
    pub upstream_error: Option<PortError>,
    /// Host CC current advertisement in mA. Zero means default USB power or no valid
    /// reading.
    pub host_allowance_ma: u16,
    pub host_limit_ma: u16,
    pub ch224_current_50ma: Option<u8>,
    pub input_pdos: [u32; 7],
    pub input_requested_mv: u16,
    pub power_budget_mw: u32,
    pub i2c_timeouts: u32,
    pub i2c_recoveries: u32,
    pub i2c_isolated: u8,
    pub i2c_root_fault: bool,
    /// Number of ports the supply policy can power, including host-powered attachments.
    pub available_ports: u8,
    pub supply: Supply,
    pub button: Option<ButtonEvent>,
    pub confirmed_restore: Option<RestoreSelection>,
    pub host: Option<HostSession>,
    pub settings: Settings,
    pub presets: Presets,
}

impl Status {
    /// Strip continuous measurements and timestamps for change detection.
    pub fn state(mut self) -> Self {
        self.uptime_ms = 0;
        self.revision = 0;
        self.bus_mv = None;
        for thermistor in &mut self.thermistors {
            thermistor.mc = None;
        }
        self.rp_die_mc = None;
        self.power_monitors = self.power_monitors.map(|_| PowerMonitors::default());
        self.upstream_cc = None;
        for port in &mut self.ports {
            port.vbus_mv = None;
            port.current_ua = None;
            port.monitor_mv = None;
        }
        self
    }

    pub fn reserved_mw(&self) -> u32 {
        self.ports.iter().map(|port| port.reserved_mw).sum()
    }

    pub fn restore_session(&self) -> Option<u32> {
        self.host
            .filter(|host| host.restore_ready)
            .map(|host| host.id)
    }

    pub fn light(&self, port: Port) -> Light {
        self.ports[port.index()].light(self.uptime_ms, self.restore_session().is_some())
    }

    pub fn occupied_mask(&self) -> u8 {
        let mut mask = 0;
        for (i, port) in self.ports.iter().enumerate() {
            mask |= u8::from(port.occupied()) << i;
        }
        mask
    }

    /// Eligible attachments stay selected through a PD transition or a pending command.
    fn targets(&self, supports: impl Fn(&PortStatus) -> bool) -> u8 {
        let mut mask = self.held_mask();
        for (i, port) in self.ports.iter().enumerate() {
            if port.operating() || !supports(port) {
                mask &= !(1 << i);
            }
        }
        mask
    }

    pub fn signal_targets(&self, action: PortAction) -> u8 {
        self.targets(|port| port.offers(action))
    }

    pub fn restore_targets(&self) -> u8 {
        if self.restore_session().is_none() {
            return 0;
        }
        self.targets(PortStatus::supports_restore)
    }

    /// A restore route is available and the port is ready to start. Erasure still requires
    /// separate confirmation of the target ECID.
    pub fn restore_mask(&self) -> u8 {
        self.restore_targets() & self.ready_mask()
    }

    pub fn can_cycle(&self, port: Port) -> bool {
        let slot = &self.ports[port.index()];
        !self.i2c_root_fault
            && !self.input_fault
            && slot.can_switch(self.uptime_ms)
            && slot.cycle_ready()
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

    /// Powered targets, including those currently renegotiating or executing a command.
    pub fn held_mask(&self) -> u8 {
        if self.i2c_root_fault || self.input_fault {
            return 0;
        }
        let mut mask = 0;
        for (i, port) in self.ports.iter().enumerate() {
            if port.powered_attachment() && !port.restoring() {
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
    extern crate std;

    use std::string::ToString;

    use super::*;

    #[test]
    fn labels_fit_the_screen_and_validate_on_the_wire() {
        for text in ["", "A1708 #2", "abcdefghijklmnop"] {
            let name = Label::new(text).unwrap();
            let mut buf = [0; MAX_PACKET];
            assert_eq!(decode::<Label>(encode(&text, &mut buf).unwrap()), Ok(name));
            assert_eq!(name.as_str(), text);
        }
        for text in [" abc", "abc ", "abc\t1", "Desk😺", "abcdefghijklmnopq"] {
            let mut buf = [0; MAX_PACKET];
            assert!(decode::<Label>(encode(&text, &mut buf).unwrap()).is_err());
        }
    }

    #[test]
    fn physical_ports_reject_invalid_wire_values() {
        for port in Port::ALL {
            assert_eq!(postcard::from_bytes(&[port.number()]), Ok(port));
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
    fn a_supply_takes_only_what_the_converter_can_set() {
        for (millivolts, milliamps, valid) in [
            (4200, 50, true),
            (20_000, 4000, true),
            (4760, 1450, true),
            (4180, 1000, false),
            (20_020, 1000, false),
            (12_010, 1000, false),
            (12_000, 0, false),
            (12_000, 4050, false),
            (12_000, 1010, false),
        ] {
            let policy = PowerPolicy::Supply(Setpoint {
                millivolts,
                milliamps,
            });
            assert_eq!(policy.valid(), valid, "{policy}");
        }
    }

    #[test]
    fn readings_alone_leave_the_state_unchanged() {
        let mut status = Status {
            power_monitors: Some(PowerMonitors::default()),
            ..Status::default()
        };
        let state = status.state();
        assert_ne!(state, Status::default().state());
        status.uptime_ms = 9;
        status.revision = 4;
        status.bus_mv = Some(1);
        status.thermistors[0].mc = Some(2);
        status.rp_die_mc = Some(-2125);
        status.power_monitors = Some(PowerMonitors {
            brick_input_ua: Some(-3),
            brick_input_mv: Some(20_000),
            host_input_ua: Some(3),
            host_input_mv: Some(5000),
            brick_logic_ua: Some(4),
            side_power_ua: Some(5),
            brick_die_mc: Some(42_250),
            host_die_mc: Some(31_000),
        });
        status.upstream_cc = Some([1, 0]);
        status.ports[3].vbus_mv = Some(7);
        status.ports[3].current_ua = Some(8);
        status.ports[3].monitor_mv = Some(9);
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
            input_fault: true,
            host_limiter_fault: true,
            host_limiter_assertions: u32::MAX,
            host_power_short: true,
            ports: [PortStatus {
                vbus_mv: Some(u16::MAX),
                vbus_ok: true,
                current_ua: Some(i32::MIN),
                monitor_mv: Some(u16::MAX),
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
                command_generation: u32::MAX,
                command_result: CommandResult::Failed(CommandError::Transmission),
                supply: Supply::External,
                cable: Some(CableMarker::Identity([u32::MAX; 4])),
                pd_source_pdos: [u32::MAX; 4],
                pd_request: Some(u32::MAX),
                pd_sink_pdos: [u32::MAX; 7],
                pd_identity: Some([u32::MAX; 3]),
                reserved_mw: u32::MAX,
                power_policy: PowerPolicy::Supply(Setpoint {
                    millivolts: u16::MAX,
                    milliamps: u16::MAX,
                }),
                type_c_ma: u16::MAX,
                contract_mv: u16::MAX,
                contract_ma: u16::MAX,
                pd_transition: true,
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
                debug_usb_mapped: Some(true),
                link: Some(Link::Usb3),
                operation: Some(OperationStatus {
                    kind: JobKind::Restore,
                    ecid: u64::MAX,
                    phase: OperationPhase::Failed(StepKind::Restore),
                    progress: 100,
                }),
                restore_access: RestoreAccess::InDfu,
                observed: Some(Observed {
                    usb: Usb::Apple(AppleMode::KisDfu),
                    ecid: Some(u64::MAX),
                }),
                ecid: Some(u64::MAX),
                request: Some(Request {
                    action: PortAction::PowerCycle,
                    at_ms: u64::MAX,
                }),
                fetch: Some(u8::MAX),
            }; PORT_COUNT],
            bus_mv: Some(u16::MAX),
            thermistors: [Thermistor {
                location: ThermistorLocation::CoreRegulator,
                mc: Some(i32::MIN),
            }; 2],
            rp_die_mc: Some(i32::MIN),
            power_monitors: Some(PowerMonitors {
                brick_input_ua: Some(i32::MIN),
                brick_input_mv: Some(u32::MAX),
                host_input_ua: Some(i32::MIN),
                host_input_mv: Some(u32::MAX),
                brick_logic_ua: Some(i32::MIN),
                side_power_ua: Some(i32::MIN),
                brick_die_mc: Some(i32::MIN),
                host_die_mc: Some(i32::MIN),
            }),
            upstream_fusb_device_id: Some(u8::MAX),
            upstream_cc: Some([u8::MAX; 2]),
            upstream_orientation: Some(Orientation::Cc2),
            upstream_error: Some(error),
            host_allowance_ma: u16::MAX,
            host_limit_ma: u16::MAX,
            ch224_current_50ma: Some(u8::MAX),
            input_pdos: [u32::MAX; 7],
            input_requested_mv: u16::MAX,
            power_budget_mw: u32::MAX,
            i2c_timeouts: u32::MAX,
            i2c_recoveries: u32::MAX,
            i2c_isolated: u8::MAX,
            i2c_root_fault: true,
            available_ports: u8::MAX,
            supply: Supply::External,
            button: Some(ButtonEvent {
                id: u32::MAX,
                session: Some(u32::MAX),
                gesture: Gesture::Restore,
                ports: 31,
                generations: [u32::MAX; PORT_COUNT],
            }),
            confirmed_restore: Some(RestoreSelection {
                session: u32::MAX,
                request: u32::MAX,
                ecids: [u64::MAX; PORT_COUNT],
            }),
            host: Some(HostSession {
                id: u32::MAX,
                restore_ready: true,
                internet_sharing: true,
                restore_remaining_secs: Some(u32::MAX),
            }),
            settings: Settings {
                name: Label::new("ABCDEFGHIJKLMNOP").unwrap(),
                port_labels: [Label::new("ABCDEFGHIJKLMNOP").unwrap(); PORT_COUNT],
                brightness: u8::MAX,
            },
            presets: Presets {
                slots: [Some(Preset {
                    name: Label::new("ABCDEFGHIJKLMNOP").unwrap(),
                    policies: [PowerPolicy::Supply(Setpoint {
                        millivolts: u16::MAX,
                        milliamps: u16::MAX,
                    }); PORT_COUNT],
                }); PRESET_COUNT],
                boot: Some(u8::MAX),
            },
        };
        let mut buffer = [0; MAX_PACKET];
        let packet = encode(&status, &mut buffer).unwrap();
        assert_eq!(decode::<Status>(packet), Ok(status));
        for end in 0..packet.len() {
            assert!(decode::<Status>(&packet[..end]).is_err());
        }
    }

    #[test]
    fn preset_names_stay_unique_and_removal_clears_the_boot_choice() {
        use PresetChange::{Boot, Remove, Save};
        let mut policies = [PowerPolicy::Automatic; PORT_COUNT];
        policies[1] = PowerPolicy::Limit(30);
        let named = |text, policies| Preset {
            name: Label::new(text).unwrap(),
            policies,
        };
        let bench = named("Bench", policies);
        let presets = Presets::default().changed(Save(0, bench)).unwrap();
        assert_eq!(presets.slot("Bench"), Some(0));
        let mut invalid = policies;
        invalid[0] = PowerPolicy::Limit(81);
        for refused in [
            Save(1, bench),
            Save(1, named("", policies)),
            Save(1, named("Desk", invalid)),
            Save(4, named("Desk", policies)),
            Remove(1),
            Boot(Some(1)),
            Boot(Some(4)),
        ] {
            assert_eq!(presets.changed(refused), None, "{refused:?}");
        }
        let renamed = presets.changed(Save(0, named("Desk", policies))).unwrap();
        assert_eq!(
            (renamed.slot("Bench"), renamed.slot("Desk")),
            (None, Some(0))
        );
        let boot = presets.changed(Boot(Some(0))).unwrap();
        assert_eq!(boot.at_boot(), Some(bench));
        assert_eq!(boot.changed(Boot(None)), Some(presets));
        assert_eq!(boot.changed(Remove(0)), Some(Presets::default()));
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
                operation: Some(OperationStatus {
                    kind: JobKind::Restore,
                    ecid: u64::MAX,
                    phase: OperationPhase::Running,
                    progress: 100,
                }),
                fetch: Some(100),
            }); PORT_COUNT],
        };
        let mut buffer = [0; MAX_PACKET];
        assert_eq!(decode(encode(&report, &mut buffer).unwrap()), Ok(report));
    }

    #[test]
    fn actions_require_a_supported_route_and_a_ready_port() {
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
        assert_eq!(
            status.signal_targets(PortAction::Dfu) & status.ready_mask(),
            0b00001
        );
        assert_eq!(
            status.signal_targets(PortAction::Restart) & status.ready_mask(),
            0b00101
        );
        assert_eq!(status.restore_mask(), 0);
        status.host = Some(HostSession {
            id: 1,
            restore_ready: false,
            internet_sharing: false,
            restore_remaining_secs: None,
        });
        assert_eq!(status.restore_mask(), 0);
        status.host = Some(HostSession {
            id: 1,
            restore_ready: true,
            internet_sharing: false,
            restore_remaining_secs: None,
        });
        assert_eq!(status.restore_mask(), 0b10001);
        assert!(!status.ports[0].offers(PortAction::Enable(None)));
        assert!(status.ports[0].offers(PortAction::MapDebugUsb));
        assert!(status.ports[2].offers(PortAction::UnmapDebugUsb));
        assert!(!status.ports[1].offers(PortAction::MapDebugUsb));
        let job = |phase| {
            Some(OperationStatus {
                kind: JobKind::Restore,
                ecid: 42,
                phase,
                progress: 0,
            })
        };
        status.ports[4].operation = job(OperationPhase::Preparing);
        assert_eq!(status.ready_mask(), 0b11111);
        assert_eq!(status.restore_mask(), 0b00001);
        status.ports[4].operation = job(OperationPhase::Running);
        assert_eq!(status.ready_mask(), 0b01111);
        status.ports[4].operation = None;
        status.ports[0].pd_transition = true;
        assert_eq!(status.restore_targets(), 0b10001);
        assert_eq!(status.restore_mask(), 0b10000);
        status.ports[4].command_result = CommandResult::Pending;
        assert_eq!(status.restore_mask(), 0);
        status.input_fault = true;
        assert_eq!(status.restore_targets(), 0);
        status.input_fault = false;
        assert_eq!(
            status.signal_targets(PortAction::Dfu) & status.ready_mask(),
            0
        );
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
        assert_eq!(status.restore_mask(), 1);
        status.ports[0].observed = seen(AppleMode::Booted, 7);
        assert_eq!(status.restore_mask(), 0);
        status.ports[0].restore_access = RestoreAccess::InRecovery;
        status.ports[0].observed = seen(AppleMode::Recovery, 42);
        assert_eq!(status.restore_mask(), 1);
        status.ports[0].restore_access = RestoreAccess::EnterRecovery;
        assert_eq!(status.restore_mask(), 0);
    }

    #[test]
    fn each_port_light_means_what_the_board_readme_says() {
        use Hue::*;
        use OperationPhase::*;
        let light = |hue, pulse| Light {
            hue,
            pulse,
            dim: false,
        };
        // DFU over USB, DFU and restart, as a Mac's DFU port lists them.
        let ready = PortStatus {
            state: PortState::Contract,
            debug_actions: DebugActions::Listed([
                0x0606, 0x0106, 0x0105, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ]),
            ..PortStatus::default()
        };
        let empty = |state| PortStatus {
            state,
            ..PortStatus::default()
        };
        let ready_in = |state| PortStatus { state, ..ready };
        let listing = |debug_actions| PortStatus {
            debug_actions,
            ..ready
        };
        let seeing = |usb| PortStatus {
            observed: Some(Observed { usb, ecid: Some(1) }),
            ..ready
        };
        let asked = |action, port| PortStatus {
            request: Some(Request { action, at_ms: 0 }),
            ..port
        };
        let job = |phase, port| PortStatus {
            operation: Some(OperationStatus {
                kind: JobKind::Restore,
                ecid: 1,
                phase,
                progress: 42,
            }),
            ..port
        };
        let faulted = |port| PortStatus {
            error: Some(PortError::Voltage),
            ..port
        };
        let (dfu, booted) = (Usb::Apple(AppleMode::Dfu), Usb::Apple(AppleMode::Booted));
        // A Lightning iPad that answers no Apple debug but can enter recovery through its
        // host.
        let paired = PortStatus {
            debug_actions: DebugActions::Silent,
            restore_access: RestoreAccess::EnterRecovery,
            ecid: Some(1),
            ..seeing(booted)
        };
        // Details left over from the last device.
        let stale = PortStatus {
            state: PortState::Unattached,
            ..asked(PortAction::Dfu, job(Complete, seeing(dfu)))
        };
        let waiting = PortStatus {
            orientation: Some(Orientation::Cc1),
            ..empty(PortState::WaitingPower)
        };
        let amber = Light {
            hue: Amber,
            pulse: false,
            dim: true,
        };
        for (index, (port, restore_ready, shown)) in [
            (stale, true, light(Off, false)),
            (empty(PortState::Disabled), false, light(Off, false)),
            (empty(PortState::Supplying), false, light(Cyan, false)),
            (empty(PortState::Discharging), false, light(Off, false)),
            (empty(PortState::WaitingPower), false, light(Off, false)),
            (waiting, false, amber),
            (
                faulted(empty(PortState::Unattached)),
                false,
                light(Red, false),
            ),
            (empty(PortState::Fault), false, light(Red, false)),
            (
                faulted(job(Running, seeing(Usb::Absent))),
                true,
                light(Red, false),
            ),
            (listing(DebugActions::Pending), false, light(White, false)),
            (ready_in(PortState::Ready), false, light(White, false)),
            (ready, false, light(Green, false)),
            (paired, true, light(Green, false)),
            (paired, false, light(White, false)),
            // Only DFU enumeration confirms a DFU request.
            (asked(PortAction::Dfu, ready), false, light(White, true)),
            (
                asked(PortAction::Dfu, seeing(booted)),
                false,
                light(White, true),
            ),
            (
                asked(PortAction::Dfu, seeing(Usb::Apple(AppleMode::PortDfu))),
                false,
                light(White, true),
            ),
            (
                asked(PortAction::Dfu, seeing(Usb::Apple(AppleMode::Kis))),
                false,
                light(White, true),
            ),
            (
                asked(PortAction::Dfu, seeing(Usb::Apple(AppleMode::KisDfu))),
                false,
                light(Green, false),
            ),
            (
                asked(PortAction::Restart, seeing(dfu)),
                false,
                light(White, true),
            ),
            (job(Preparing, seeing(dfu)), true, light(Purple, true)),
            (job(Running, seeing(Usb::Absent)), true, light(Purple, true)),
            // The host's report is missing. The job still owns the port.
            (job(Running, ready), false, light(Purple, false)),
            (
                job(Complete, seeing(Usb::Absent)),
                true,
                light(Green, false),
            ),
            (
                job(Failed(StepKind::Restore), seeing(Usb::Absent)),
                true,
                light(Amber, true),
            ),
            (job(Trust, seeing(booted)), true, light(Amber, true)),
            (job(Unlock, seeing(booted)), true, light(Amber, true)),
            (job(Unlock, ready), false, light(Purple, false)),
            (
                job(OnDevice(StepKind::Activate), seeing(booted)),
                true,
                light(Amber, true),
            ),
            (
                job(Unconfirmed(StepKind::Restore), ready),
                true,
                light(Amber, true),
            ),
            (
                job(Failed(StepKind::RequestEnrollment), ready),
                true,
                light(Amber, true),
            ),
            (
                asked(PortAction::Dfu, job(NotStarted, ready)),
                true,
                light(White, true),
            ),
            (
                faulted(job(Unlock, seeing(booted))),
                true,
                light(Red, false),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(port.light(0, restore_ready), shown, "case {index}");
        }
        assert!(job(Running, ready).operating());
        assert_eq!(
            asked(PortAction::Dfu, ready).light(REQUEST_MS, false),
            light(Green, false)
        );
    }

    #[test]
    fn info_keeps_its_layout_and_skips_fields_added_later() {
        let info = Info {
            protocol: 0x1234,
            firmware: [0, 1, 0],
            build: Build([0xab; 20]),
            debug_assertions: false,
            name: Label::new("Desk").unwrap(),
            hardware: HardwareId::V1_0_0,
        };
        let mut buffer = [0; MAX_PACKET];
        let length = encode(&info, &mut buffer).unwrap().len();
        let mut expected = [0xab; 32];
        expected[..5].copy_from_slice(&[0xb4, 0x24, 0, 1, 0]);
        expected[25..].copy_from_slice(&[0, 4, b'D', b'e', b's', b'k', 1]);
        assert_eq!(&buffer[..length], &expected);
        buffer[length] = 7;
        assert_eq!(Info::decode(&buffer[..length + 1]), Ok(info));
        assert_eq!(decode::<Info>(&buffer[..length + 1]), Err(Malformed));
        assert_eq!(Info::decode(&buffer[..length - 1]), Err(Malformed));
        buffer[length - 1] = 0x80;
        assert_eq!(Info::decode(&buffer[..length]), Err(Malformed));
        let newer = Info {
            hardware: HardwareId(0x1234),
            ..info
        };
        assert_eq!(
            Info::decode(encode(&newer, &mut buffer).unwrap()),
            Ok(newer)
        );
    }

    #[test]
    fn a_build_displays_its_first_four_bytes() {
        let build = Build(core::array::from_fn(|i| i as u8 + 1));
        assert_eq!(build.to_string(), "01020304");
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
}
