//! A hub's and a port's details as plain text, for the `iasis` command and the diagnostic
//! report. With diagnostics, the evidence behind the details follows them in the same block.

pub mod words;

use std::fmt::Write as _;

use chrono::{DateTime, Utc};
use iasis_api::{
    AppleMode, Companion, Diagnostics, HubView, OperationState, PortStatus, PortUsb, PortView,
    PowerAgreement, SetupAction, SharingPort, Shortage, State, Topology, Usb, UsbDevice,
};
use iasis_protocol::{
    self as protocol, CableMarker, FaultSample, PortFaults, PortState, Thermistor,
};

use crate::view;

/// Labelled lines with the values lined up, for one object's details.
#[derive(Default)]
pub struct Details {
    lines: Vec<Line>,
}

enum Line {
    Row {
        label: String,
        value: String,
        /// A continuous measurement, which a piped watch leaves out.
        reading: bool,
    },
    Gap,
}

impl Details {
    pub fn add(&mut self, label: impl Into<String>, value: impl Into<String>) {
        self.push(label.into(), value.into(), false);
    }

    pub fn add_some(&mut self, label: &str, value: Option<impl Into<String>>) {
        if let Some(value) = value {
            self.add(label, value);
        }
    }

    /// A measurement that changes continuously, such as a voltage or a temperature.
    pub fn reading(&mut self, label: &str, value: impl Into<String>) {
        self.push(label.into(), value.into(), true);
    }

    /// Several values under one label, one per line.
    pub fn add_all(&mut self, label: &str, values: impl IntoIterator<Item = String>) {
        for (index, value) in values.into_iter().enumerate() {
            self.add(if index == 0 { label } else { "" }, value);
        }
    }

    /// Set the evidence apart from the details above it.
    pub fn gap(&mut self) {
        self.lines.push(Line::Gap);
    }

    fn push(&mut self, label: String, value: String, reading: bool) {
        if !value.is_empty() {
            self.lines.push(Line::Row {
                label,
                value,
                reading,
            });
        }
    }

    pub fn render(&self, indent: usize) -> String {
        let width = self
            .rows()
            .map(|(label, ..)| label.len())
            .max()
            .unwrap_or(0);
        let mut text = String::new();
        for line in &self.lines {
            match line {
                Line::Row { label, value, .. } => {
                    writeln!(text, "{:indent$}{label:width$}  {value}", "").unwrap();
                }
                Line::Gap => text.push('\n'),
            }
        }
        text
    }

    fn rows(&self) -> impl Iterator<Item = (&str, &str, bool)> {
        self.lines.iter().filter_map(|line| match line {
            Line::Row {
                label,
                value,
                reading,
            } => Some((label.as_str(), value.as_str(), *reading)),
            Line::Gap => None,
        })
    }
}

/// An object's heading and its details.
pub struct Section {
    pub heading: String,
    pub details: Details,
}

impl Section {
    pub fn render(&self) -> String {
        format!("{}\n{}", self.heading, self.details.render(2))
    }

    /// Each row as a pipe shows it, keyed by what it describes. Measurements are left out, or a
    /// pipe would print one every second.
    pub fn events(&self) -> Vec<(String, String)> {
        let (mut label, mut index) = ("", 0);
        let mut events = Vec::new();
        for (row, value, reading) in self.details.rows() {
            index += 1;
            if !row.is_empty() {
                (label, index) = (row, 0);
            }
            if !reading {
                events.push((
                    format!("{}/{label}/{index}", self.heading),
                    format!("{}  {label}  {value}", self.heading),
                ));
            }
        }
        events
    }
}

/// Sections with a blank line between them.
pub fn render(sections: &[Section]) -> String {
    sections
        .iter()
        .map(Section::render)
        .collect::<Vec<_>>()
        .join("\n")
}

/// What a view needs beyond the object it shows.
#[derive(Clone, Copy)]
pub struct Context<'a> {
    pub state: &'a State,
    pub now: DateTime<Utc>,
}

/// A hub's details. With its diagnostics, the hub's evidence follows.
pub fn hub(cx: Context, hub: &HubView, diagnostics: Option<&Diagnostics>) -> Section {
    let mut details = Details::default();
    if hub.name != hub.title {
        details.add("Name", hub.name.clone());
    }
    details.add("Serial", hub.serial.clone());
    details.add_some("Hardware", hub.hardware.clone());
    details.add("IasisOS", hub.firmware.clone());
    if !hub.ports.is_empty() {
        details.add("Power source", words::supply(hub));
        details.add_some("PD contract", hub.supply_profile.map(words::supply_profile));
        details.add_some(
            "Input power",
            hub.measured_input_mw.map(words::measured_watts),
        );
        details.add_some(
            "Used",
            hub.measured_output_mw
                .map(|used| words::used(used, hub.pool)),
        );
        details.add_some("Reserved", hub.pool.map(words::reserved));
        details.add_some("Upstream", hub.upstream_mbps.map(words::rate));
        details.add("Session", if hub.host { "This computer" } else { "None" });
        details.add("Button restores", words::switch(hub.restores));
        details.add("Brightness", format!("{}%", hub.brightness));
        let used = hub
            .ports
            .iter()
            .filter(|port| port.occupied || port.has_usb())
            .count();
        details.add("Ports", format!("{used} of {} in use", hub.ports.len()));
    }
    details.add_all("Notice", notices(cx.state, hub));
    if let Some(diagnostics) = diagnostics {
        details.gap();
        details.add_all(
            "Supply profiles",
            hub.supply_profiles
                .iter()
                .map(|&profile| words::supply_profile(profile)),
        );
        hub_evidence(&mut details, diagnostics);
    }
    Section {
        heading: hub.title.clone(),
        details,
    }
}

/// The hub's details and evidence, then each port's.
pub fn hub_verbose(cx: Context, view: &HubView, diagnostics: &Diagnostics) -> Vec<Section> {
    let mut sections = vec![hub(cx, view, Some(diagnostics))];
    for row in &view.ports {
        sections.push(port(cx, view, row, Some(diagnostics)));
    }
    sections
}

fn hub_evidence(details: &mut Details, diagnostics: &Diagnostics) {
    let status = &diagnostics.status;
    details.reading("Uptime", uptime(status.uptime_ms));
    details.add(
        "Reset",
        format!(
            "CHIP_RESET {:#x}, WATCHDOG_REASON {}",
            status.reset_reason, status.watchdog_reason
        ),
    );
    details.add("Started by update", words::yes(status.retained_update));
    details.add("Budget", words::watts(status.power_budget_mw));
    details.add("Reserved", words::watts(status.reserved_mw()));
    details.reading("Bus voltage", measured(status.bus_mv.map(u32::from)));
    details.add(
        "Input requested",
        words::volts(status.input_requested_mv.into()),
    );
    details.add_some(
        "Input limit",
        status
            .ch224_current_50ma
            .map(|units| words::amps(u32::from(units) * 50)),
    );
    details.add("Input fault", words::yes(status.input_fault));
    if let Some(monitors) = status.power_monitors {
        let input = view::measured_mw(monitors.brick_input_mv, monitors.brick_input_ua);
        details.reading("Input voltage", measured(monitors.brick_input_mv));
        details.reading("Input current", current(monitors.brick_input_ua));
        details.reading("Input power", drawn(input));
        details.reading("External 5V current", current(monitors.brick_logic_ua));
        details.reading("Host voltage", measured(monitors.host_input_mv));
        details.reading("Host current", current(monitors.host_input_ua));
        details.reading("CM5 current", current(monitors.side_power_ua));
    }
    details.add(
        "Host Rp",
        match status.host_allowance_ma {
            0 => "Default or unreadable".into(),
            milliamps => words::amps(milliamps.into()),
        },
    );
    if status.host_limit_ma > 0 {
        details.add("Host limit", words::amps(status.host_limit_ma.into()));
    }
    details.add_some(
        "Host orientation",
        status.upstream_orientation.map(|side| side.to_string()),
    );
    details.add_some(
        "Host error",
        status
            .upstream_error
            .map(|error| words::capitalised(&error.to_string())),
    );
    details.add("Host limiter", pin(status.host_limiter_fault));
    details.add(
        "Limiter assertions",
        status.host_limiter_assertions.to_string(),
    );
    details.add("Host shortage", words::yes(status.host_power_short));
    details.add("USB 2 hub", path(&diagnostics.hub));
    details.add_some("USB matching", diagnostics.unmapped.clone());
    details.add("I2C timeouts", status.i2c_timeouts.to_string());
    details.add("I2C recoveries", status.i2c_recoveries.to_string());
    details.add(
        "I2C isolated",
        match status.i2c_isolated {
            0 => "None".into(),
            mask => format!("Channels {mask:#04x}"),
        },
    );
    details.add("I2C root fault", words::yes(status.i2c_root_fault));
    for Thermistor { location, mc } in status.thermistors {
        details.reading(words::beside(location), temperature(mc));
    }
    details.reading("RP2354 die", temperature(status.rp_die_mc));
    if let Some(monitors) = status.power_monitors {
        details.reading("Input monitor die", temperature(monitors.brick_die_mc));
        details.reading("Host monitor die", temperature(monitors.host_die_mc));
    }
}

/// A port's details. With its hub's diagnostics, the port's evidence follows.
pub fn port(
    cx: Context,
    hub: &HubView,
    port: &PortView,
    diagnostics: Option<&Diagnostics>,
) -> Section {
    let mut details = Details::default();
    details.add_some("Label", port.label.clone());
    details.add_some("Device", words::device(port));
    details.add_some("Model", port.model.clone());
    details.add_some("Serial", port.serial.clone());
    details.add_some("ECID", port.ecid.as_deref().map(words::ecid));
    details.add_some("System", port.system.as_ref().map(words::system));
    details.add_some("Mode", port.mode.map(words::mode));
    details.add_some("USB link", words::usb(port));
    details.add_some("USB ID", port.usb_device.as_ref().map(words::usb_id));
    details.add_all(
        "Connected",
        port.connected_devices
            .iter()
            .map(|device| match &device.product {
                Some(product) => format!("{product}, {}", words::usb_id(device)),
                None => words::usb_id(device),
            }),
    );
    details.add_some("PD partner", port.pd_partner.as_ref().map(words::usb_id));
    if let Some(cable) = &port.cable {
        let kind = if cable.active { "Active" } else { "Passive" };
        details.add(
            "Cable type",
            if cable.supported {
                kind.to_owned()
            } else {
                format!("{kind} (unsupported)")
            },
        );
        details.add_some(
            "Rated current",
            cable.milliamps.map(|ma| match ma {
                0 => "No VBUS".into(),
                _ => words::amps(ma.into()),
            }),
        );
        details.add_some("USB rating", cable.usb.clone());
    }
    if port.debug_usb {
        details.add("Debug USB", "Yes");
    }
    match port.usb {
        Some(Usb::InterfaceUnavailable) => details.add("Interface", "Unavailable"),
        Some(Usb::Ambiguous) if port.connected_devices.is_empty() => {
            details.add("Devices", "Several USB devices");
        }
        _ => {}
    }
    if port.has_usb() && port.enabled && !port.occupied {
        details.add("CC", "Unattached");
    }
    match port.feed {
        iasis_api::Supply::External => details.add("Power source", "External"),
        iasis_api::Supply::Host => details.add("Power source", "Host"),
        iasis_api::Supply::Off if diagnostics.is_some() => details.add("Power feed", "Off"),
        iasis_api::Supply::Off => {}
    }
    if let Some(power) = port.power {
        let label = match power.agreement {
            PowerAgreement::Pd => "PD contract",
            PowerAgreement::TypeC => "Advertised power",
            PowerAgreement::Supply => "Setpoint",
        };
        details.add(label, words::reading(power));
    }
    if hub.has_power_monitors {
        details.reading("Used", drawn(port.measured_mw));
    }
    if port.feed == iasis_api::Supply::External || port.reserved_mw != 0 {
        details.add("Reserved", words::watts(port.reserved_mw));
    }
    details.add_some("Policy", words::separate_policy(port).map(words::policy));
    let summary = status(cx, port);
    if !matches!(port.status, PortStatus::Finished { .. })
        && port.intervention().is_none()
        && port.mode.map(words::mode) != Some(summary.as_str())
    {
        details.add("Status", summary);
    }
    details.add_some("Action", port.hint.as_ref().map(|hint| hint.detail.clone()));
    for op in &port.operations {
        if op.state != OperationState::Running {
            details.add(
                words::job_kind(op.kind),
                words::with_detail(op.status.clone(), op),
            );
        }
    }
    details.add_some("Job", port.job.map(|id| id.to_string()));
    if let Some(shared) = sharing(cx.state, hub, port) {
        let activity = if shared.active { "Active" } else { "Inactive" };
        details.add(
            "Internet Sharing",
            shared.problem.as_deref().unwrap_or(activity),
        );
    }
    if let Some(needs) = &port.needs {
        let missing = cx.state.missing.iter().find(|missing| &missing.id == needs);
        details.add(
            "Needs",
            missing.map_or(needs.clone(), |missing| missing.name.clone()),
        );
    }
    details.add("Commands", commands(port).join(", "));
    if let Some(diagnostics) = diagnostics {
        let state = &diagnostics.status.ports[port.number.index()];
        let usb = diagnostics
            .ports
            .iter()
            .find(|usb| usb.number == port.number);
        details.gap();
        port_evidence(&mut details, port, state, usb, diagnostics);
    }
    Section {
        heading: format!("{} port {}", hub.title, port.number.number()),
        details,
    }
}

/// The commands that would act on the port now.
pub fn commands(port: &PortView) -> Vec<&'static str> {
    let mut commands = Vec::new();
    if port.restore {
        commands.extend(["restore", "revive"]);
    }
    if port.dfu == Some(iasis_api::DfuAction::Enter) {
        commands.push("dfu");
    }
    if port.restart {
        commands.push("restart");
    }
    if matches!(
        port.advance_setup,
        Some(SetupAction::Check | SetupAction::Advance)
    ) {
        commands.push("advance-setup");
    }
    commands
}

fn port_evidence(
    details: &mut Details,
    row: &PortView,
    state: &protocol::PortStatus,
    usb: Option<&PortUsb>,
    diagnostics: &Diagnostics,
) {
    details.add("Connection", connection(state.state));
    details.add_some(
        "CC orientation",
        state.orientation.map(|side| side.to_string()),
    );
    details.add_some(
        "Cable marker",
        state.cable.map(|marker| match marker {
            CableMarker::Absent => "None",
            CableMarker::Silent => "No reply",
            CableMarker::Unidentified => "No identity",
            CableMarker::Identity(_) => "Identified",
        }),
    );
    details.add("Attachment", state.generation.to_string());
    if row.power != state.power() {
        details.add(
            "Latest output",
            state
                .power()
                .map(|power| words::power(power, false))
                .unwrap_or_else(|| "None".into()),
        );
    }
    details.add_all("Source PDOs", pdos(&state.pd_source_pdos));
    details.add_all("Sink PDOs", pdos(&state.pd_sink_pdos));
    details.add_some("Request", request(state));
    if state.type_c_ma > 0 {
        details.add("Type-C current", words::amps(state.type_c_ma.into()));
    }
    details.reading("VBUS", measured(state.vbus_mv.map(u32::from)));
    if diagnostics.status.power_monitors.is_some() {
        details.reading("Monitor voltage", measured(state.monitor_mv.map(u32::from)));
        details.reading("Current", current(state.current_ua));
    }
    details.add(
        "Hub link",
        match state.link {
            Some(protocol::Link::Down) => "None",
            Some(protocol::Link::Usb2) => "USB 2",
            Some(protocol::Link::Usb3) => "USB 3",
            None => "Unknown",
        },
    );
    details.add(
        "Debug actions",
        words::capitalised(&state.debug_actions.to_string()),
    );
    details.add("Fault pins", fault_pins(state.faults));
    details.add(
        "Hard resets",
        format!(
            "{} sent, {} received",
            state.hard_resets_sent, state.hard_resets_received
        ),
    );
    details.add("Rejected requests", state.requests_rejected.to_string());
    details.add("PD write retries", state.pd_write_retries.to_string());
    details.add("Faults", state.recoveries.to_string());
    details.add_some(
        "Error",
        state
            .error
            .map(|error| words::capitalised(&error.to_string())),
    );
    if let Some(sample) = state.fault_sample {
        details.add_all("First fault", first_fault(sample));
    }
    let Some(usb) = usb else {
        return;
    };
    details.add("USB 2 path", path(&usb.usb2));
    details.add(
        "SuperSpeed path",
        match &usb.superspeed {
            Companion::Mapped { topology } => path(topology),
            Companion::Unavailable => "Unavailable".into(),
            Companion::Ambiguous => "Ambiguous".into(),
        },
    );
    if usb.devices.is_empty() {
        if diagnostics.unmapped.is_none() {
            details.add("USB devices", "None");
        }
    } else {
        details.add_all("USB devices", usb.devices.iter().map(usb_device));
    }
    if row.occupied {
        details.add(
            "DFU",
            usb.dfu_refusal
                .as_deref()
                .map_or("Available".into(), words::capitalised),
        );
    }
}

fn connection(state: PortState) -> &'static str {
    match state {
        PortState::Disabled => "Off",
        PortState::WaitingPower => "Waiting for power",
        PortState::Unattached => "Unattached",
        PortState::Debouncing => "Debouncing CC",
        PortState::Starting => "Starting VBUS",
        PortState::Ready | PortState::Contract => "Attached",
        PortState::Supplying => "Supplying power",
        PortState::Discharging => "Releasing",
        PortState::Fault => "Held off after a fault",
    }
}

fn pdos(objects: &[u32]) -> impl Iterator<Item = String> {
    objects.iter().filter(|pdo| **pdo != 0).map(|pdo| {
        let [high, low] = [pdo >> 20, pdo >> 10].map(|field| words::volts((field & 1023) * 50));
        let current = words::amps((pdo & 1023) * 10);
        match pdo >> 30 {
            0 => format!("{low} {current}"),
            1 => format!("{low}-{high} {}", words::watts((pdo & 1023) * 250)),
            2 => format!("{low}-{high} {current}"),
            _ => format!("{pdo:#010x}"),
        }
    })
}

/// The offer a sink took, and whether it wanted more.
fn request(state: &protocol::PortStatus) -> Option<String> {
    let request = state.pd_request?;
    let position = (request >> 28) & 7;
    let [operating, most] = [request >> 10, request].map(|field| (field & 1023) * 10);
    let mut text = format!("PDO {position}, {}", words::amps(operating));
    if most != operating {
        write!(text, " of {}", words::amps(most)).unwrap();
    }
    if request & (1 << 26) != 0 {
        text.push_str(", needs more power");
    }
    Some(text)
}

fn pin(asserted: bool) -> &'static str {
    if asserted { "Asserted" } else { "Clear" }
}

fn fault_pins(pins: Option<PortFaults>) -> String {
    pins.map_or("Unknown".into(), |pins| {
        format!(
            "Power {}, CC {}",
            pin(pins.power).to_lowercase(),
            pin(pins.cc).to_lowercase()
        )
    })
}

/// The fault sample the firmware keeps from the first fault since boot.
fn first_fault(sample: FaultSample) -> Vec<String> {
    let contract = |contract: Option<protocol::FaultContract>| {
        contract.map_or("none".into(), |contract| {
            format!(
                "{} {} (limit {})",
                words::volts(contract.millivolts.into()),
                words::amps(contract.operating_ma.into()),
                words::amps(contract.limit_ma.into())
            )
        })
    };
    vec![
        format!("At {}", uptime(sample.uptime_ms)),
        connection(sample.state).into(),
        format!(
            "VBUS {}",
            sample
                .vbus_mv
                .map(u32::from)
                .map_or("unknown".into(), words::measured_volts)
        ),
        sample
            .faults
            .map_or("Fault pins unknown".into(), |pins| fault_pins(Some(pins))),
        format!("Contract {}", contract(sample.contract)),
        format!("Pending contract {}", contract(sample.target)),
    ]
}

fn measured(millivolts: Option<u32>) -> String {
    millivolts.map_or("Unknown".into(), words::measured_volts)
}

fn current(microamps: Option<i32>) -> String {
    microamps.map_or("Unknown".into(), words::measured_amps)
}

fn drawn(milliwatts: Option<i32>) -> String {
    milliwatts.map_or("Unknown".into(), words::measured_watts)
}

fn temperature(millidegrees: Option<i32>) -> String {
    millidegrees.map_or("Unknown".into(), words::celsius)
}

/// Hub uptime to the millisecond, so it lines up with the hub's log.
fn uptime(milliseconds: u64) -> String {
    let seconds = milliseconds / 1000;
    let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
    let exact = format!("{}.{:03}s", seconds % 60, milliseconds % 1000);
    match (hours, minutes) {
        (0, 0) => exact,
        (0, _) => format!("{minutes}m {exact}"),
        _ => format!("{hours}h {minutes}m {exact}"),
    }
}

fn usb_device(device: &UsbDevice) -> String {
    let mut parts = vec![format!(
        "{:04x}:{:04x}",
        device.vendor_id, device.product_id
    )];
    if let Some(product) = &device.product {
        parts[0].push_str(&format!(" {product}"));
    }
    if let Some(apple) = &device.apple {
        parts.push(
            match apple.mode {
                AppleMode::Dfu => "DFU",
                AppleMode::KisDfu => "DFU over Debug USB",
                AppleMode::Kis => "Debug USB",
                AppleMode::PortDfu => "Port DFU",
                AppleMode::Recovery => "recovery",
                // A booted iPad can use the restore OS's product ID.
                AppleMode::Restore => "restore or booted",
                AppleMode::Booted => "booted",
            }
            .into(),
        );
        parts.extend(apple.model.clone());
        parts.extend(
            apple
                .ecid
                .as_deref()
                .map(|ecid| format!("ECID {}", words::ecid(ecid))),
        );
    }
    parts.push(device.speed.to_string());
    parts.push(path(&device.topology));
    parts.extend(
        device
            .serial_number
            .as_ref()
            .map(|serial| format!("serial {serial}")),
    );
    parts.join(", ")
}

/// A bus and port chain as `bus-1.2.3`.
fn path(topology: &Topology) -> String {
    let chain: Vec<_> = topology.port_chain.iter().map(u8::to_string).collect();
    format!("{}-{}", topology.bus, chain.join("."))
}

/// The port's status, with what the agent knows beyond the port, such as the download a
/// restore waits for.
pub fn status(cx: Context, port: &PortView) -> String {
    if port.status == PortStatus::WaitingForImage
        && let Some(fetch) = &cx.state.images.fetch
        && port.awaiting.as_ref() == Some(&fetch.id)
    {
        let percent = fetch.done * 100 / fetch.bytes.max(1);
        let mut text = format!("Downloading image {percent}%");
        if let Some(left) = fetch
            .estimated_completion_at
            .and_then(|at| words::remaining(at, cx.now))
        {
            text.push_str(&format!(" — {left}"));
        }
        return text;
    }
    words::status(port, cx.now)
}

pub fn sharing<'a>(state: &'a State, hub: &HubView, port: &PortView) -> Option<&'a SharingPort> {
    state
        .sharing
        .as_ref()?
        .ports
        .iter()
        .find(|shared| shared.hub == hub.serial && shared.port == port.number)
}

/// What needs doing on this hub, in the order it should be done.
pub fn notices(state: &State, hub: &HubView) -> Vec<String> {
    let mut notices = Vec::new();
    if let Some(update) = &hub.update {
        let run = format!("Run `iasis hub update {}`.", argument(hub));
        notices.push(if update.required {
            format!(
                "IasisOS {} doesn't work with this version of Iasis. {run}",
                hub.firmware
            )
        } else {
            format!("IasisOS {} is available. {run}", update.version)
        });
    }
    match hub.shortage {
        Some(Shortage::NoPower) => notices.push("The ports need external power.".into()),
        Some(Shortage::Limit) => notices.push("Host power limit reached.".into()),
        None => {}
    }
    notices.extend(hub.notice.clone());
    for missing in &state.missing {
        if hub
            .ports
            .iter()
            .any(|port| port.needs.as_ref() == Some(&missing.id))
        {
            notices.push(match &missing.url {
                Some(url) => format!("{} Get it from {url}", missing.reason),
                None => missing.reason.clone(),
            });
        }
    }
    notices
}

/// Prefer a readable hub in commands people can paste. Fall back to the serial if the name
/// isn't unique or can't be quoted the same way in common shells.
pub fn argument(view: &HubView) -> String {
    let name = &view.name;
    // The agent disambiguates titles before a command filters the list of hubs.
    if name == &view.title
        && !name.is_empty()
        && crate::parse_serial(name).is_err()
        && !name.starts_with('-')
        && name
            .chars()
            .all(|ch| ch.is_alphanumeric() || " ._-".contains(ch))
    {
        if name.contains(' ') {
            format!("\"{name}\"")
        } else {
            name.clone()
        }
    } else {
        view.serial.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pipe_skips_measurements_and_labels_each_row() {
        let mut details = Details::default();
        details.add("Power", "External");
        details.reading("VBUS", "5.00V");
        details.add_all("Notice", ["One".to_owned(), "Two".to_owned()]);
        let section = Section {
            heading: "Bench".into(),
            details,
        };
        let events: Vec<_> = section.events().into_iter().map(|(_, line)| line).collect();
        assert_eq!(
            events,
            [
                "Bench  Power  External",
                "Bench  Notice  One",
                "Bench  Notice  Two"
            ]
        );
    }
}
