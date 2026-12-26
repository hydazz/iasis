//! Each port and hub as the apps show it. The agent settles the words, their order and what
//! takes precedence, so every app says the same thing. Apps choose icons, colours and layout,
//! and keep what follows the selection or the clock.

use serde::{Deserialize, Serialize};

use crate::{
    DeviceKind, DeviceMode, HubView, JobKind, OperationState, PortPower, PortStatus, PortView,
    PowerAgreement, PowerPolicy, SharingPort, Shortage, State, Supply, SupplyVoltage, Usb,
    UsbIdentity, UsbLink,
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortDisplay {
    /// What's attached. Absent for an empty port or one that's off.
    pub name: Option<Name>,
    /// Follows the name in a list of devices, for what the marks can't say.
    pub status: Option<Remark>,
    /// Follows the name in a list of power outputs.
    pub power_status: Option<Remark>,
    /// A limit or priority.
    pub policy: Option<String>,
    /// What the port supplies: the measured power, else the setpoint, the agreement or a
    /// source other than the hub's.
    pub rating: Option<String>,
    pub power: Option<Mark<PowerMark>>,
    pub link: Option<Mark<UsbLink>>,
    pub sharing: Option<Mark<SharingMark>>,
    pub activity: Option<Activity>,
    /// The fault, or how to resolve a limitation of the connection.
    pub note: Option<Remark>,
    pub details: PortDetails,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Name {
    pub text: String,
    /// Stands in for a device nothing has named.
    pub placeholder: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Remark {
    pub text: String,
    /// Something failed.
    pub alert: bool,
}

/// An icon's meaning and its tooltip.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark<Kind> {
    pub kind: Kind,
    pub help: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerMark {
    On,
    /// A manual output.
    Supply,
    Off,
    Waiting,
    Fault,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SharingMark {
    Active,
    Problem,
}

/// The port's one mark for an operation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    pub kind: ActivityMark,
    /// The ordered operations don't already describe this activity.
    #[serde(default)]
    pub standalone: bool,
    /// Known progress. Absent while the operation runs without a figure.
    pub percent: Option<u8>,
    pub help: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityMark {
    Progress,
    Complete,
    Intervention,
    Failed,
    Unconfirmed,
}

/// One labelled value in a details pane.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fact {
    pub label: String,
    pub value: String,
    pub help: Option<String>,
    /// Explanation offered through an info button beside the label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub info: Option<String>,
    pub alert: bool,
    /// A reading the client keeps current while the fact is on screen. `value` holds its
    /// place until the first one.
    pub live: Option<Reading>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reading {
    /// The timeline's `average_mv`.
    Voltage,
}

/// The port's facts by group, in order. An empty group isn't shown.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortDetails {
    pub identity: Vec<Fact>,
    pub connection: Vec<Fact>,
    pub cable: Vec<Fact>,
    /// Devices behind a third-party USB hub, by name and USB ID.
    pub connected: Vec<Fact>,
    pub power: Vec<Fact>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubDisplay {
    /// What the hub's header calls out: an access error, else a power shortage.
    pub message: Option<String>,
    /// The link to the host.
    pub link: Option<Mark<UsbLink>>,
    pub budget: Option<Budget>,
    /// Each port's policy now in port order, as a new preset would store it.
    pub policies: Vec<String>,
    pub power: Vec<Fact>,
    pub about: Vec<Fact>,
}

/// Power against the budget in whole watts, with the exact figures as the tooltip. A hub
/// that measures shows what its ports use. Others show what's reserved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budget {
    pub text: String,
    pub help: String,
}

impl Fact {
    fn new(label: &str, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            help: None,
            info: None,
            alert: false,
            live: None,
        }
    }

    fn help(mut self, help: Option<impl Into<String>>) -> Self {
        self.help = help.map(Into::into);
        self
    }

    fn info(mut self, text: &str) -> Self {
        self.info = Some(text.into());
        self
    }
}

/// Describe every hub and port, once the state is otherwise complete.
pub fn fill(state: &mut State) {
    let sharing = state.sharing.as_ref().map_or(&[][..], |all| &all.ports);
    for hub in &mut state.hubs {
        for index in 0..hub.ports.len() {
            let number = hub.ports[index].number;
            let shared = sharing
                .iter()
                .find(|shared| shared.hub == hub.serial && shared.port == number);
            if supplies(&hub.ports[index]) {
                hub.ports[index].kind = Some(DeviceKind::PowerSupply);
            }
            hub.ports[index].display = port(hub, &hub.ports[index], shared);
        }
        hub.display = self::hub(hub);
    }
}

/// A supply drives the port even without a USB device.
fn supplies(port: &PortView) -> bool {
    port.occupied && matches!(port.power_policy, PowerPolicy::Supply(_))
}

const WAITING_FOR_DRIVER: &str = "Waiting for USB driver";

/// The host sees the device but has bound no driver to its USB interface.
fn needs_driver(port: &PortView) -> bool {
    port.enabled && port.usb == Some(Usb::InterfaceUnavailable)
}

fn port(hub: &HubView, port: &PortView, shared: Option<&SharingPort>) -> PortDisplay {
    let activity = activity(port);
    let status = status(port, &activity);
    PortDisplay {
        name: name(port),
        power_status: power_status(port, &status),
        status,
        policy: match port.power_policy {
            PowerPolicy::Limit(_) | PowerPolicy::Priority(_) => Some(policy(port.power_policy)),
            PowerPolicy::Automatic | PowerPolicy::Supply(_) => None,
        },
        rating: rating(hub, port),
        power: power_mark(port),
        link: port.link.filter(|_| port.enabled).map(|link| Mark {
            kind: link,
            help: link_title(link, port.link_mbps),
        }),
        sharing: shared.filter(|_| port.enabled).and_then(|shared| {
            let (kind, help) = match &shared.problem {
                Some(problem) => (SharingMark::Problem, format!("Internet sharing: {problem}")),
                None if shared.active => (SharingMark::Active, "Sharing internet over USB".into()),
                None => return None,
            };
            Some(Mark { kind, help })
        }),
        note: match (&port.fault, &port.hint) {
            (Some(fault), _) => Some(Remark {
                text: fault.clone(),
                alert: true,
            }),
            (None, Some(hint)) => Some(Remark {
                text: hint.detail.clone(),
                alert: false,
            }),
            (None, None) => needs_driver(port).then(|| Remark {
                text: WAITING_FOR_DRIVER.into(),
                alert: false,
            }),
        },
        details: PortDetails {
            identity: identity(port),
            connection: connection(hub, port, shared),
            cable: cable(port),
            connected: port.connected_devices.iter().map(connected).collect(),
            power: power(hub, port),
        },
        activity,
    }
}

fn name(port: &PortView) -> Option<Name> {
    if !port.enabled {
        return None;
    }
    let placeholder = |text: &str| Name {
        text: text.into(),
        placeholder: true,
    };
    if let Some(name) = &port.device {
        return Some(Name {
            text: name.clone(),
            placeholder: false,
        });
    }
    if supplies(port) {
        return Some(Name {
            text: "Power Supply".into(),
            placeholder: false,
        });
    }
    if port.status == PortStatus::Identifying {
        return Some(placeholder("Identifying…"));
    }
    port.occupied.then(|| placeholder("Unknown Device"))
}

fn activity(port: &PortView) -> Option<Activity> {
    let standalone = match port.status {
        PortStatus::EnteringDfu | PortStatus::DfuUnconfirmed => true,
        // A running operation reports its own restart.
        PortStatus::Restarting => !port
            .operations
            .iter()
            .any(|op| op.state == OperationState::Running),
        _ => port.operations.is_empty(),
    };
    let mark = |kind, help: &str| Activity {
        standalone,
        kind,
        percent: None,
        help: help.into(),
    };
    Some(match port.status {
        PortStatus::WaitingForImage => mark(ActivityMark::Progress, "Waiting for image"),
        PortStatus::Restarting => mark(ActivityMark::Progress, "Restarting"),
        PortStatus::EnteringDfu => mark(ActivityMark::Progress, "Entering DFU"),
        PortStatus::DfuUnconfirmed => mark(ActivityMark::Unconfirmed, "DFU unconfirmed"),
        PortStatus::Working { kind, percent, .. } => match port.intervention() {
            Some(instruction) => mark(ActivityMark::Intervention, instruction),
            None => Activity {
                kind: ActivityMark::Progress,
                standalone,
                percent: percent.filter(|&percent| percent > 0),
                help: working(kind, percent),
            },
        },
        PortStatus::Finished { .. } => {
            let operation = port.operation()?;
            let kind = match operation.state {
                OperationState::Running => ActivityMark::Progress,
                OperationState::Complete => ActivityMark::Complete,
                OperationState::Intervention => ActivityMark::Intervention,
                OperationState::Failed => ActivityMark::Failed,
                OperationState::Unconfirmed => ActivityMark::Unconfirmed,
            };
            match port.intervention() {
                Some(instruction) => mark(kind, instruction),
                None => mark(
                    kind,
                    &format!(
                        "{} {}",
                        job_kind(operation.kind),
                        operation.status.to_lowercase()
                    ),
                ),
            }
        }
        _ => return None,
    })
}

/// What needs the operator wins over an idle mode. The marks cover the rest.
fn status(port: &PortView, activity: &Option<Activity>) -> Option<Remark> {
    if !port.enabled || port.status == PortStatus::WaitingForPower {
        return None;
    }
    let failed = activity
        .as_ref()
        .is_some_and(|activity| activity.kind == ActivityMark::Failed);
    let remark = |text: String| {
        Some(Remark {
            text,
            alert: failed || port.fault.is_some(),
        })
    };
    if let Some(operation) = port.operation() {
        let subject = match operation.kind {
            JobKind::AdvanceSetup => "Setup",
            kind => job_kind(kind),
        };
        match operation.state {
            OperationState::Intervention => return remark(operation.status.clone()),
            OperationState::Failed => return remark(format!("{subject} failed")),
            OperationState::Unconfirmed => return remark(format!("{subject} unconfirmed")),
            OperationState::Running | OperationState::Complete => {}
        }
    }
    if let Some(hint) = &port.hint {
        return remark(hint.title.clone());
    }
    if needs_driver(port) {
        return remark(WAITING_FOR_DRIVER.into());
    }
    match port.status {
        PortStatus::WaitingForImage => remark("Waiting for image".into()),
        PortStatus::DfuUnconfirmed => remark("DFU unconfirmed".into()),
        PortStatus::Supplying { voltage } => output(voltage).map(str::to_owned).and_then(remark),
        _ => None,
    }
}

fn power_status(port: &PortView, status: &Option<Remark>) -> Option<Remark> {
    if let Some(fault) = &port.fault {
        return Some(Remark {
            text: fault.clone(),
            alert: true,
        });
    }
    if port.status == PortStatus::WaitingForPower {
        return Some(Remark {
            text: "Waiting for power".into(),
            alert: false,
        });
    }
    status.clone()
}

fn alternate_source(hub: &HubView, port: &PortView) -> Option<&'static str> {
    (port.enabled && port.feed != hub.supply)
        .then(|| source(port.feed))
        .flatten()
}

fn port_source(hub: &HubView, port: &PortView) -> Option<Fact> {
    let fact = Fact::new("Power Source", alternate_source(hub, port)?);
    if hub.supply == Supply::External && port.feed == Supply::Host {
        return Some(fact.info(
            "A port can stay on host power to avoid interrupting a restore or when there isn't enough external power.",
        ));
    }
    Some(fact)
}

fn rating(hub: &HubView, port: &PortView) -> Option<String> {
    if let Some(source) = alternate_source(hub, port) {
        return Some(source.into());
    }
    if let Some(used) = port.measured_mw.filter(|_| port.enabled) {
        return Some(measured_watts(used, 1));
    }
    if let PowerPolicy::Supply(setpoint) = port.power_policy {
        return Some(voltage_and_current(setpoint.millivolts, setpoint.milliamps));
    }
    port.power
        .map(|power| voltage_and_current(power.millivolts, power.milliamps))
}

fn power_mark(port: &PortView) -> Option<Mark<PowerMark>> {
    let (kind, help) = if let Some(fault) = &port.fault {
        (PowerMark::Fault, fault.clone())
    } else if !port.enabled {
        (PowerMark::Off, "Power off".into())
    } else if port.status == PortStatus::WaitingForPower {
        let help = match &port.hint {
            Some(hint) => format!("Waiting for power. {}", hint.detail),
            None => "Waiting for power".into(),
        };
        (PowerMark::Waiting, help)
    } else {
        let source = source(port.feed)?;
        match port.power {
            Some(power) => (
                if power.agreement == PowerAgreement::Supply {
                    PowerMark::Supply
                } else {
                    PowerMark::On
                },
                format!("{} {}", agreement(power.agreement), reading(power)),
            ),
            None => (PowerMark::On, format!("{source} power")),
        }
    };
    Some(Mark { kind, help })
}

fn identity(port: &PortView) -> Vec<Fact> {
    let mut facts = Vec::new();
    if let Some(mode) = port.mode {
        let mode = match mode {
            DeviceMode::Dfu => "DFU",
            DeviceMode::PortDfu => "Port DFU",
            DeviceMode::Recovery => "Recovery",
            DeviceMode::Restore => "Restore",
            DeviceMode::Booted => "Booted",
        };
        facts.push(Fact::new("State", mode));
    }
    if let Some(system) = &port.system {
        let system = format!("{} {} ({})", system.os, system.version, system.build);
        facts.push(Fact::new("System", system));
    }
    if let Some(usb) = &port.usb_device {
        facts.push(Fact::new("USB ID", usb_id(usb)).help(usb.vendor.as_deref()));
    }
    if let Some(serial) = &port.serial {
        facts.push(Fact::new("Serial Number", serial));
    }
    // Matches the hexadecimal ECID shown in Apple Configurator.
    if let Some(ecid) = port
        .ecid
        .as_deref()
        .and_then(|ecid| u64::from_str_radix(ecid, 16).ok())
    {
        facts.push(Fact::new("ECID", format!("{ecid:#X}")));
    }
    facts
}

fn connection(hub: &HubView, port: &PortView, shared: Option<&SharingPort>) -> Vec<Fact> {
    let location = format!("{} · {}", hub.title, port.number.number());
    let mut facts = vec![Fact::new("Port", location)];
    if let Some(label) = &port.label {
        facts.push(Fact::new("Label", label));
    }
    if let Some(link) = port.link {
        facts.push(Fact::new("USB Link", link_title(link, port.link_mbps)));
    }
    if port.debug_usb {
        facts.push(Fact::new("Debug USB", "Detected").info(
            "Apple uses this USB bridge to identify and restore devices. It can also appear during normal use.",
        ));
    }
    if let Some(partner) = &port.pd_partner {
        let id = usb_id(partner);
        let partner = match &partner.vendor {
            Some(vendor) => format!("{vendor} ({id})"),
            None => id,
        };
        facts.push(Fact::new("PD Partner", partner));
    }
    facts.extend(port_source(hub, port));
    if let Some(power) = port.power {
        if power.agreement == PowerAgreement::Supply {
            facts.push(voltage());
        }
        facts.push(Fact::new(agreement(power.agreement), reading(power)));
    }
    facts.extend(supply_output(port));
    // The agent shares only with a booted Apple device on USB, so other devices have no row.
    if let Some(shared) = shared {
        facts.push(match &shared.problem {
            Some(problem) => Fact {
                alert: true,
                ..Fact::new("Internet Sharing", problem)
            },
            None if shared.active => Fact::new("Internet Sharing", "Active"),
            None => Fact::new("Internet Sharing", "Inactive"),
        });
    }
    if let Some(orientation) = &port.orientation {
        facts.push(Fact::new("CC Orientation", orientation));
    }
    facts
}

fn cable(port: &PortView) -> Vec<Fact> {
    let Some(cable) = &port.cable else {
        return Vec::new();
    };
    let kind = if cable.active { "Active" } else { "Passive" };
    let mut facts = vec![Fact::new(
        "Cable Type",
        if cable.supported {
            kind.to_owned()
        } else {
            format!("{kind} (unsupported)")
        },
    )];
    if let Some(milliamps) = cable.milliamps {
        facts.push(Fact::new(
            "Rated Current",
            match milliamps {
                0 => "No VBUS".into(),
                milliamps => amps(milliamps.into()),
            },
        ));
    }
    if let Some(usb) = &cable.usb {
        facts.push(Fact::new("USB Rating", usb).help(Some(
            "USB signalling per lane reported by the cable marker.",
        )));
    }
    facts
}

fn connected(device: &UsbIdentity) -> Fact {
    Fact::new(
        device.product.as_deref().unwrap_or("Unknown Device"),
        usb_id(device),
    )
    .help(device.vendor.as_deref())
}

fn power(hub: &HubView, port: &PortView) -> Vec<Fact> {
    let mut facts = Vec::new();
    facts.extend(port_source(hub, port));
    facts.push(voltage());
    if hub.has_power_monitors {
        let reading = |value: Option<String>| value.unwrap_or_else(|| "—".into());
        facts.push(Fact::new(
            "Current",
            reading(port.measured_ua.map(measured_amps)),
        ));
        facts.push(Fact::new(
            "Power",
            reading(port.measured_mw.map(|used| measured_watts(used, 2))),
        ));
    }
    // The policy's own controls show a setpoint.
    if let Some(power) = port
        .power
        .filter(|power| power.agreement != PowerAgreement::Supply)
    {
        facts.push(Fact::new(agreement(power.agreement), reading(power)));
    }
    facts.extend(supply_output(port));
    if port.reserved_mw > 0 {
        facts.push(Fact::new("Reserved", watts(port.reserved_mw)));
    }
    facts
}

fn voltage() -> Fact {
    Fact {
        live: Some(Reading::Voltage),
        ..Fact::new("Voltage", "—")
    }
}

fn supply_output(port: &PortView) -> Option<Fact> {
    let PortStatus::Supplying { voltage } = port.status else {
        return None;
    };
    output(voltage).map(|output| Fact::new("Output", output))
}

fn hub(hub: &HubView) -> HubDisplay {
    let budget = hub.pool.map(|pool| {
        let whole = |milliwatts: i64| (milliwatts + 500).div_euclid(1000);
        let total = whole(pool.budget_mw.into());
        match hub.measured_output_mw {
            Some(used) => Budget {
                text: format!("{} / {total} W", whole(used.into())),
                help: format!(
                    "{} of {} used",
                    measured_watts(used, 1),
                    watts(pool.budget_mw)
                ),
            },
            None => Budget {
                text: format!("{} / {total} W", whole(pool.reserved_mw.into())),
                help: format!(
                    "{} of {} reserved",
                    watts(pool.reserved_mw),
                    watts(pool.budget_mw)
                ),
            },
        }
    });
    let mut power = Vec::new();
    if !hub.ports.is_empty() {
        let on_host =
            hub.supply == Supply::Host || hub.ports.iter().any(|port| port.feed == Supply::Host);
        let allowance = hub.host_allowance_ma.filter(|_| on_host);
        // A contract or host allowance already says where the power comes from.
        if hub.supply_profile.is_none() && allowance.is_none() {
            power.push(Fact::new(
                "Power Source",
                source(hub.supply).unwrap_or("Off"),
            ));
        }
        if let Some(profile) = hub.supply_profile {
            power.push(Fact::new(
                "PD Contract",
                profile_reading(profile.millivolts, profile.milliamps),
            ));
        }
        if let Some(input) = hub.measured_input_mw {
            power.push(Fact::new("Input Power", measured_watts(input, 1)));
        }
        if let Some(pool) = hub.pool {
            let of = |spent: String| format!("{spent} of {}", watts(pool.budget_mw));
            if let Some(used) = hub.measured_output_mw {
                power.push(Fact::new("Used", of(measured_watts(used, 1))));
            }
            power.push(Fact::new("Reserved", of(watts(pool.reserved_mw))).info(
                "Reservations include power offered to devices and estimated losses. Iasis can renegotiate to make room for another device.",
            ));
        }
        if let Some(allowance) = allowance {
            power.push(Fact::new("Host Allowance", amps(allowance.into())));
        }
        if let Some(limit) = hub.host_limit_ma.filter(|_| on_host) {
            power.push(Fact::new("Shared by Ports", amps(limit.into())));
        }
    }
    let mut about = vec![
        Fact::new("Serial Number", &hub.serial),
        Fact::new(
            "Hardware Version",
            hub.hardware.as_deref().unwrap_or("Unknown"),
        ),
    ];
    if !hub.firmware.is_empty() {
        about.push(Fact::new("IasisOS", &hub.firmware));
    }
    HubDisplay {
        message: hub.notice.clone().or(hub.shortage.map(|shortage| {
            match shortage {
                Shortage::NoPower => "Needs power",
                Shortage::Limit => "Power limit reached",
            }
            .into()
        })),
        link: hub.upstream_mbps.map(|mbps| {
            let kind = if mbps >= 5000 {
                UsbLink::Usb3
            } else {
                UsbLink::Usb2
            };
            Mark {
                kind,
                help: format!("Connected at {}", link_title(kind, Some(mbps))),
            }
        }),
        budget,
        policies: policies(
            &hub.ports
                .iter()
                .map(|port| port.power_policy)
                .collect::<Vec<_>>(),
        ),
        power,
        about,
    }
}

/// What's under way, such as `Restoring 43%`.
pub fn working(kind: JobKind, percent: Option<u8>) -> String {
    let text = match (kind, percent) {
        (JobKind::Restore, None) => "Preparing restore",
        (JobKind::Revive, None) => "Preparing revive",
        (JobKind::Restore, _) => "Restoring",
        (JobKind::Revive, _) => "Reviving",
        (JobKind::AdvanceSetup, _) => "Advancing setup",
    };
    match percent.filter(|&percent| percent > 0) {
        Some(percent) => format!("{text} {percent}%"),
        None => text.into(),
    }
}

/// How a supply's output differs from its setpoint.
pub fn output(voltage: SupplyVoltage) -> Option<&'static str> {
    match voltage {
        SupplyVoltage::AtSetpoint => None,
        SupplyVoltage::Below => Some("Below setpoint"),
        SupplyVoltage::Above => Some("Above setpoint"),
        SupplyVoltage::Unavailable => Some("Voltage unavailable"),
    }
}

pub fn job_kind(kind: JobKind) -> &'static str {
    match kind {
        JobKind::Restore => "Restore",
        JobKind::Revive => "Revive",
        JobKind::AdvanceSetup => "Advance Setup",
    }
}

fn source(supply: Supply) -> Option<&'static str> {
    match supply {
        Supply::External => Some("External"),
        Supply::Host => Some("Host"),
        Supply::Off => None,
    }
}

fn agreement(agreement: PowerAgreement) -> &'static str {
    match agreement {
        PowerAgreement::Pd => "PD Contract",
        PowerAgreement::TypeC => "Advertised Power",
        PowerAgreement::Supply => "Setpoint",
    }
}

/// An agreement with the power it allows. A setpoint's current is only a limit.
fn reading(power: PortPower) -> String {
    match power.agreement {
        PowerAgreement::Supply => voltage_and_current(power.millivolts, power.milliamps),
        PowerAgreement::Pd | PowerAgreement::TypeC => {
            profile_reading(power.millivolts, power.milliamps)
        }
    }
}

/// Such as `15 V 3 A (45 W)`.
fn profile_reading(millivolts: u16, milliamps: u16) -> String {
    let microwatts = u64::from(millivolts) * u64::from(milliamps);
    format!(
        "{} ({} W)",
        voltage_and_current(millivolts, milliamps),
        scaled(microwatts, 1_000_000)
    )
}

fn policy(policy: PowerPolicy) -> String {
    match policy {
        PowerPolicy::Automatic => "Automatic".into(),
        PowerPolicy::Limit(watts) => format!("Limit {watts} W"),
        PowerPolicy::Priority(watts) => format!("Priority {watts} W"),
        PowerPolicy::Supply(setpoint) => format!(
            "Supply {}",
            voltage_and_current(setpoint.millivolts, setpoint.milliamps)
        ),
    }
}

/// Every port's policy in port order, Automatic included.
pub(crate) fn policies(policies: &[PowerPolicy]) -> Vec<String> {
    policies.iter().map(|&set| policy(set)).collect()
}

fn voltage_and_current(millivolts: u16, milliamps: u16) -> String {
    format!(
        "{} V {}",
        scaled(millivolts.into(), 1000),
        amps(milliamps.into())
    )
}

fn amps(milliamps: u64) -> String {
    if (1..1000).contains(&milliamps) {
        format!("{milliamps} mA")
    } else {
        format!("{} A", scaled(milliamps, 1000))
    }
}

/// Rounded to 0.1 W, where an agreement gives the exact figure.
fn watts(milliwatts: u32) -> String {
    format!("{} W", scaled(u64::from(milliwatts + 50) / 100, 10))
}

/// Fixed decimals keep a changing reading the same width.
fn measured_watts(milliwatts: i32, decimals: usize) -> String {
    format!("{:.decimals$} W", f64::from(milliwatts) / 1000.0)
}

fn measured_amps(microamps: i32) -> String {
    if microamps.unsigned_abs() < 1_000_000 {
        format!("{:.0} mA", f64::from(microamps) / 1000.0)
    } else {
        format!("{:.2} A", f64::from(microamps) / 1e6)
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

fn usb_id(device: &UsbIdentity) -> String {
    format!("{:04x}:{:04x}", device.vendor_id, device.product_id)
}

/// Such as `USB 3 (10 Gb/s)`.
fn link_title(link: UsbLink, mbps: Option<u16>) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Hint, OperationSummary, Pool, Setpoint, fixtures};

    /// Hub A's port by number, described again after a change.
    fn port(state: &mut State, number: usize) -> PortDisplay {
        fill(state);
        state.hubs[0].ports[number - 1].display.clone()
    }

    fn row(state: &mut State, number: usize) -> &mut PortView {
        &mut state.hubs[0].ports[number - 1]
    }

    fn operation(kind: JobKind, state: OperationState, detail: Option<&str>) -> OperationSummary {
        OperationSummary {
            kind,
            state,
            status: format!("{state:?}"),
            detail: detail.map(Into::into),
        }
    }

    fn remark(text: &str, alert: bool) -> Option<Remark> {
        Some(Remark {
            text: text.into(),
            alert,
        })
    }

    #[test]
    fn an_attachment_takes_the_best_name_known() {
        let mut state = fixtures::state();
        let name = |state: &mut State| {
            let name = port(state, 2).name?;
            Some((name.text, name.placeholder))
        };
        row(&mut state, 2).device = None;
        row(&mut state, 2).status = PortStatus::Identifying;
        assert_eq!(name(&mut state), Some(("Identifying…".into(), true)));
        row(&mut state, 2).status = PortStatus::Idle;
        assert_eq!(name(&mut state), Some(("Unknown Device".into(), true)));
        row(&mut state, 2).power_policy = PowerPolicy::Supply(Setpoint {
            millivolts: 12_000,
            milliamps: 1500,
        });
        assert_eq!(name(&mut state), Some(("Power Supply".into(), false)));
        assert_eq!(row(&mut state, 2).kind, Some(DeviceKind::PowerSupply));
        row(&mut state, 2).device = Some("USB Serial".into());
        assert_eq!(name(&mut state), Some(("USB Serial".into(), false)));
        row(&mut state, 2).enabled = false;
        assert_eq!(name(&mut state), None);
    }

    /// The port's status names the operation whose result the row shows.
    #[test]
    fn a_result_that_needs_attention_follows_the_name() {
        let mut state = fixtures::state();
        let row = &mut state.hubs[0].ports[3];
        row.hint = None;
        row.status = PortStatus::Finished {
            kind: JobKind::AdvanceSetup,
        };
        row.operations = vec![
            operation(JobKind::Restore, OperationState::Complete, None),
            operation(
                JobKind::AdvanceSetup,
                OperationState::Failed,
                Some("Invalid Profile (MCProfileErrorDomain 1000)"),
            ),
        ];
        let shown = port(&mut state, 4);
        assert_eq!(shown.status, remark("Setup failed", true));
        assert_eq!(shown.activity.unwrap().kind, ActivityMark::Failed);

        let row = &mut state.hubs[0].ports[3];
        row.status = PortStatus::Finished {
            kind: JobKind::Restore,
        };
        row.operations = vec![
            operation(
                JobKind::Restore,
                OperationState::Unconfirmed,
                Some("Installation complete. Erase not confirmed."),
            ),
            operation(JobKind::AdvanceSetup, OperationState::Complete, None),
        ];
        let shown = port(&mut state, 4);
        assert_eq!(shown.status, remark("Restore unconfirmed", false));
        assert_eq!(shown.activity.unwrap().kind, ActivityMark::Unconfirmed);
    }

    #[test]
    fn a_device_without_a_driver_says_what_it_waits_for() {
        let mut state = fixtures::state();
        let row = row(&mut state, 2);
        row.hint = None;
        row.usb = Some(Usb::InterfaceUnavailable);
        let shown = port(&mut state, 2);
        assert!(shown.status.is_some());
        assert_eq!(shown.note, shown.status);
    }

    #[test]
    fn only_activity_outside_the_listed_operations_needs_its_own_description() {
        let mut state = fixtures::state();
        let standalone = |state: &mut State| port(state, 1).activity.unwrap().standalone;
        row(&mut state, 1).operations =
            vec![operation(JobKind::Restore, OperationState::Running, None)];
        assert!(!standalone(&mut state));
        row(&mut state, 1).status = PortStatus::Restarting;
        assert!(!standalone(&mut state));
        row(&mut state, 1).operations[0].state = OperationState::Complete;
        assert!(standalone(&mut state));
        row(&mut state, 1).status = PortStatus::EnteringDfu;
        assert!(standalone(&mut state));
        row(&mut state, 1).status = PortStatus::DfuUnconfirmed;
        assert!(standalone(&mut state));
    }

    #[test]
    fn a_live_prompt_takes_precedence_over_progress() {
        let mut state = fixtures::state();
        state.hubs[0].ports[0].operations = vec![OperationSummary {
            status: "Unlock".into(),
            ..operation(
                JobKind::Restore,
                OperationState::Intervention,
                Some("Unlock the iPad"),
            )
        }];
        let shown = port(&mut state, 1);
        assert_eq!(shown.status, remark("Unlock", false));
        let activity = shown.activity.unwrap();
        assert_eq!(
            (activity.kind, activity.percent, activity.help.as_str()),
            (ActivityMark::Intervention, None, "Unlock the iPad")
        );
    }

    /// The power mark already says a port waits or tripped, so only Power spells it out.
    #[test]
    fn a_wait_or_fault_is_spelled_out_in_power_only() {
        let mut state = fixtures::state();
        let row = &mut state.hubs[0].ports[1];
        row.status = PortStatus::WaitingForPower;
        row.hint = Some(Hint {
            title: "Waiting for power".into(),
            detail: "Connect external power.".into(),
        });
        row.feed = Supply::Off;
        row.power = None;
        let shown = port(&mut state, 2);
        assert_eq!(shown.status, None);
        assert_eq!(shown.power_status, remark("Waiting for power", false));
        assert_eq!(shown.note, remark("Connect external power.", false));
        let mark = shown.power.unwrap();
        assert_eq!(mark.kind, PowerMark::Waiting);
        assert_eq!(mark.help, "Waiting for power. Connect external power.");

        let row = &mut state.hubs[0].ports[1];
        row.status = PortStatus::Fault;
        row.hint = None;
        row.fault = Some("Overcurrent".into());
        let shown = port(&mut state, 2);
        assert_eq!(shown.status, None);
        assert_eq!(shown.power_status, remark("Overcurrent", true));
        assert_eq!(shown.note, remark("Overcurrent", true));
        assert_eq!(shown.power.unwrap().kind, PowerMark::Fault);

        let row = &mut state.hubs[0].ports[1];
        row.fault = None;
        row.status = PortStatus::Off;
        row.enabled = false;
        let shown = port(&mut state, 2);
        assert_eq!((shown.status, shown.power_status), (None, None));
        assert_eq!(shown.power.unwrap().kind, PowerMark::Off);
    }

    #[test]
    fn the_rating_prefers_a_measurement_then_the_setting() {
        let mut state = fixtures::state();
        let rating = |state: &mut State| port(state, 1).rating;
        row(&mut state, 1).measured_mw = Some(17_640);
        assert_eq!(rating(&mut state).as_deref(), Some("17.6 W"));
        row(&mut state, 1).measured_mw = None;
        assert_eq!(rating(&mut state).as_deref(), Some("15 V 3 A"));
        row(&mut state, 1).power_policy = PowerPolicy::Supply(Setpoint {
            millivolts: 12_000,
            milliamps: 500,
        });
        assert_eq!(rating(&mut state).as_deref(), Some("12 V 500 mA"));
        // The setting stays in view while the port is off.
        row(&mut state, 1).enabled = false;
        row(&mut state, 1).measured_mw = Some(0);
        assert_eq!(rating(&mut state).as_deref(), Some("12 V 500 mA"));
        row(&mut state, 1).enabled = true;
        row(&mut state, 1).feed = Supply::Host;
        let host = port(&mut state, 1);
        assert_eq!(host.rating.as_deref(), Some("Host"));
        let source = |facts: &[Fact]| facts.iter().find(|f| f.label == "Power Source").cloned();
        let feed = source(&host.details.connection).unwrap();
        assert!(feed.info.is_some());
        assert_eq!(source(&host.details.power), Some(feed));
        state.hubs[0].supply = Supply::Host;
        row(&mut state, 1).measured_mw = None;
        row(&mut state, 1).power_policy = PowerPolicy::Automatic;
        row(&mut state, 1).power = None;
        let host = port(&mut state, 1);
        assert_eq!(host.rating, None);
        assert_eq!(source(&host.details.connection), None);
        assert_eq!(source(&host.details.power), None);
        let mark = host.power.unwrap();
        assert_eq!(
            (mark.kind, mark.help.as_str()),
            (PowerMark::On, "Host power")
        );
    }

    #[test]
    fn agreements_scale_their_units_and_only_a_setpoint_omits_watts() {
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
            assert_eq!(reading(power), expected);
        }
        assert_eq!(measured_amps(2_744_600), "2.74 A");
        assert_eq!(measured_amps(-24_400), "-24 mA");
    }

    #[test]
    fn a_hub_shows_use_where_it_measures_and_reservations_elsewhere() {
        let mut state = fixtures::state();
        let hub = &mut state.hubs[0];
        hub.pool = Some(Pool {
            budget_mw: 90_000,
            reserved_mw: 82_940,
        });
        hub.measured_output_mw = Some(42_570);
        fill(&mut state);
        let labels = |facts: &[Fact]| -> Vec<String> {
            facts
                .iter()
                .map(|fact| format!("{}: {}", fact.label, fact.value))
                .collect()
        };
        let shown = state.hubs[0].display.clone();
        let budget = shown.budget.unwrap();
        assert_eq!(
            (budget.text.as_str(), budget.help.as_str()),
            ("43 / 90 W", "42.6 W of 90 W used")
        );
        assert_eq!(
            labels(&shown.power),
            [
                "PD Contract: 20 V 5 A (100 W)",
                "Input Power: 56.8 W",
                "Used: 42.6 W of 90 W",
                "Reserved: 82.9 W of 90 W",
            ]
        );

        let hub = &mut state.hubs[0];
        hub.has_power_monitors = false;
        hub.measured_input_mw = None;
        hub.measured_output_mw = None;
        fill(&mut state);
        let shown = state.hubs[0].display.clone();
        let budget = shown.budget.unwrap();
        assert_eq!(
            (budget.text.as_str(), budget.help.as_str()),
            ("83 / 90 W", "82.9 W of 90 W reserved")
        );
        assert_eq!(
            labels(&shown.power),
            ["PD Contract: 20 V 5 A (100 W)", "Reserved: 82.9 W of 90 W"]
        );

        // A host allowance already says where the power comes from.
        let host = state.hubs[1].display.clone();
        assert_eq!(host.budget, None);
        assert_eq!(
            labels(&host.power),
            ["Host Allowance: 3 A", "Shared by Ports: 1.89 A"]
        );
        state.hubs[1].host_allowance_ma = None;
        fill(&mut state);
        assert_eq!(
            labels(&state.hubs[1].display.power),
            ["Power Source: Host", "Shared by Ports: 1.89 A"]
        );
    }

    #[test]
    fn a_preset_shows_every_port_in_order() {
        let supply = PowerPolicy::Supply(Setpoint {
            millivolts: 12_000,
            milliamps: 500,
        });
        let set = [
            PowerPolicy::Automatic,
            PowerPolicy::Limit(30),
            PowerPolicy::Priority(45),
            supply,
            PowerPolicy::Automatic,
        ];
        let expected = [
            "Automatic",
            "Limit 30 W",
            "Priority 45 W",
            "Supply 12 V 500 mA",
            "Automatic",
        ];
        assert_eq!(policies(&set), expected);
    }
}
