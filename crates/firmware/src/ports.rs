//! Per-port USB-C attachment, PD negotiation and fault recovery.

mod apple;
mod supply;

use core::{
    cell::{Cell, RefCell},
    fmt,
    future::pending,
};

use embassy_futures::select::{Either4, select, select3, select4};
use embassy_rp::{clocks::RoscRng, gpio::Input, mode::Async};
use embassy_sync::{blocking_mutex::raw::NoopRawMutex, signal::Signal};
use embassy_time::{Duration, Instant, Timer, with_deadline};
use iasis_firmware::{
    host_session::{power_requirements, shutting_down},
    power,
    rail::{Change, HostRail, Load, OutOfRange},
    request::{self, Tracker},
    settle::{Settle, Settling},
    short,
    timeline::Timeline,
    vbus::Recorder,
};
use iasis_pd::{
    Cable, Contract, Funding, Offers,
    apple::Discovery,
    power::{ContractHold, DemandState, Grant as Share, PortDemand, Reservation, SinkDemand},
    strikes::Strikes,
};
use iasis_protocol::{
    CableMarker, CommandError, CommandResult, DebugActions, FaultContract, FaultSample, HostReport,
    Link, LogLevel, Malformed, Milli, Orientation, PORT_COUNT, PolicyChange, PortAction,
    PortCommand, PortError, PortFaults, PortReport, PortState, PortStatus, PowerPolicy,
    PowerSample, Supply,
};
use usbpd::{
    protocol_layer::message::data::{
        request::{FixedVariableSupply, PowerSource},
        source_capabilities::SourceCapabilities,
        vendor_defined::{VdmCommand, VdmCommandType, VdmHeaderStructured},
    },
    protocol_layer::message::header::SpecificationRevision,
    source::{
        device_policy_manager::{
            CapabilityResponse, DevicePolicyManager, DrpDevicePolicyManager,
            EprDevicePolicyManager, Event, Info, SourceDpm,
        },
        policy_engine::Source,
    },
};

use crate::{
    Measured, board,
    bus::{Io, SharedIo},
    log::{self, log},
    phy::{self, PdPhy, Phy},
    stage, trip,
};

/// tCCDebounce.
const CC_DEBOUNCE: Duration = Duration::from_millis(150);
/// Bound discharge time on an externally driven connector.
const BLEED: Duration = Duration::from_millis(500);
/// tSRCDisconnect.
const DISCONNECT: Duration = Duration::from_millis(10);
/// tVBUSON.
const VBUS_ON: Duration = Duration::from_millis(275);
/// tSrcTransition, from the sink's acknowledgement of Accept.
const SOURCE_TRANSITION: Duration = Duration::from_millis(30);
/// Inside tSrcSettle.
const SETTLE: Duration = Duration::from_millis(250);
const STABLE: Duration = Duration::from_millis(10);
/// tSrcRecover.
const RECOVER: Duration = Duration::from_millis(700);
/// Reducing the converter limit after 150 ms tripped charging iPads. At
/// 500 ms the matched runs completed. Hold the old reservation as well.
/// This does not extend the PD transition or delay PS_RDY.
const SINK_SETTLE: Duration = Duration::from_millis(500);
/// The TPS55288 output discharges before it restarts.
const STAGE_REST: Duration = Duration::from_millis(250);
/// A sink can miss the first few offers while its PD controller starts.
/// Keep its initial share until it has had a chance to answer.
const PD_SILENT: Duration = Duration::from_secs(1);
/// Wait for sustained headroom before raising an offer.
const OFFER_SETTLE: Duration = Duration::from_secs(1);
/// Allow a sink to follow its first contract with another Request.
const REQUEST_QUIET: Duration = Duration::from_millis(200);
/// Space voluntary reoffers across the hub. Simultaneous voltage falls
/// can return charge to the shared input, independent of sink timing.
const REOFFER_SPACING: Duration = Duration::from_millis(200);
/// How long the first offer waits for the allocator to fund a 5 A cable. The power loop
/// allocates every few milliseconds.
const CABLE_GRANT: Duration = Duration::from_millis(50);
/// Let the shared budget settle after switching a port from presence to its converter.
const PRESENCE_SETTLE: Duration = Duration::from_millis(400);
#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub struct Grant {
    pub supply: Supply,
    pub share: Share,
    pub input_mv: u16,
    /// Propagate the external supply's Unconstrained Power flag.
    pub unconstrained: bool,
}

impl Grant {
    /// A qualified power input can also fund ports on the host fallback branch.
    fn input_supply(self) -> Supply {
        if self.input_mv != 0 {
            Supply::External
        } else {
            self.supply
        }
    }

    fn admitted(self) -> bool {
        matches!(self.share, Share::External { .. } | Share::Presence)
    }

    fn budget_mw(self) -> u32 {
        match self.share {
            Share::External { mw, .. } => mw,
            _ => 0,
        }
    }

    /// What a sink can draw without PD if the port starts or its current rises now.
    fn start(self) -> Contract {
        match self.share {
            Share::External { start, .. } => start,
            _ => Contract::USB_DEFAULT,
        }
    }
}

#[derive(Clone, Copy)]
struct Reading {
    mv: Option<u16>,
    /// A new timestamp alone does not prove the ADC made a conversion.
    conversion: u32,
    at: Instant,
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            mv: None,
            conversion: 0,
            at: Instant::MIN,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Watch {
    Unset,
    Released,
    /// Rp alternating between the lines until one shows Rd.
    Looking,
    /// Rp on the line a sink holds.
    Holding(Orientation),
}

/// Why an attachment ended without a fault. The first condition found ends it, so this
/// doesn't rule out others.
#[derive(Clone, Copy)]
enum End {
    /// The comparator read CC open. That doesn't prove the device was unplugged.
    CcOpen(When),
    Debouncing,
    NotRd,
    Disabled,
    Cycled,
    PolicyChanged,
    NoSupply,
    SupplyChanged,
    Unfunded,
    Withdrawn,
    NotEnabled,
    DebugUsbHeld,
}

enum Hold {
    Shutdown,
    Protection,
    Strikes(Supply),
}

/// When the comparator read CC open.
#[derive(Clone, Copy)]
enum When {
    Starting,
    Transition,
    Attached,
}

impl fmt::Display for End {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::CcOpen(When::Starting) => "CC read open once while VBUS was starting",
            Self::CcOpen(When::Transition) => "CC read open once during a contract change",
            Self::CcOpen(When::Attached) => "CC read open for 10ms",
            Self::Debouncing => "CC read open before VBUS was on",
            Self::NotRd => "CC wasn't Rd after the debounce",
            Self::Disabled => "port turned off",
            Self::Cycled => "cycling power",
            Self::PolicyChanged => "power policy changed",
            Self::NoSupply => "no target supply",
            Self::SupplyChanged => "supply changed",
            Self::Unfunded => "supply can't cover the port",
            Self::Withdrawn => "supply withdrawn",
            Self::NotEnabled => "starting power refused",
            Self::DebugUsbHeld => "Debug USB still mapped after a restart",
        })
    }
}

async fn until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => Timer::at(deadline).await,
        None => pending().await,
    }
}

/// Start the isolated converter at 5 V without blocking CC and fault supervision.
#[derive(Default)]
enum StageStart {
    #[default]
    Off,
    Resting(Instant),
    Settling(Instant),
    Ready,
}

impl StageStart {
    fn due(&self) -> Option<Instant> {
        match self {
            Self::Off => Some(Instant::MIN),
            Self::Resting(at) | Self::Settling(at) => Some(*at),
            Self::Ready => None,
        }
    }
}

fn sooner(next: &mut Option<Instant>, at: Instant) {
    *next = Some(next.map_or(at, |next| next.min(at)));
}

/// Hold the grant through discharge and startup until VBUS is valid again.
#[derive(Clone, Copy, Default, PartialEq)]
enum PowerCycle {
    #[default]
    Idle,
    Opening,
    Starting {
        mw: u32,
        deadline: u64,
    },
}

#[derive(Default)]
struct Shared {
    index: usize,
    status: Cell<PortStatus>,
    vbus: Cell<Reading>,
    recorder: RefCell<Recorder>,
    expected: Cell<(Supply, u16)>,
    pins: Cell<Option<PortFaults>>,
    link: Cell<Option<Link>>,
    grant: Cell<Grant>,
    demand: Cell<PortDemand>,
    action: Cell<Option<(PortCommand, Instant)>>,
    rearm: Cell<bool>,
    power_policy: Cell<PowerPolicy>,
    /// The boot preset made this port a supply and it hasn't run yet. It waits for an input
    /// that covers it, where any other supply turns off.
    awaiting_input: Cell<bool>,
    requested: Cell<Option<(u32, Instant)>>,
    power_cycle: Cell<PowerCycle>,
    withdrawn: Cell<bool>,
    precharge_failed: Cell<bool>,
    report: Cell<Option<PortReport>>,
    /// Pair the ECID with the attachment generation on which it was observed.
    identity: Cell<Option<(u32, u64)>>,
    tracker: Cell<Tracker>,
    wake: Signal<NoopRawMutex, ()>,
    reoffer: Signal<NoopRawMutex, ()>,
    converted: Signal<NoopRawMutex, ()>,
}

impl Shared {
    fn update(&self, change: impl FnOnce(&mut PortStatus)) {
        let before = self.status.get();
        let mut status = before;
        change(&mut status);
        self.status.set(status);
        if status.state != before.state {
            log!(Info, port self.index, "{}", status.state);
        }
        if power_requirements(&status) != power_requirements(&before)
            || status.command_result != before.command_result
        {
            self.wake.signal(());
            self.reoffer.signal(());
        }
    }

    /// A new power grant can wait on the existing 5 V attachment only while the host
    /// switch is still closed. The allowance guard can open it independently.
    fn can_keep_host_attachment(&self, grant: Grant) -> bool {
        let port = self.status.get();
        matches!(grant.share, Share::External { .. })
            && port.supply == Supply::HostPresence
            && matches!(port.state, PortState::Ready | PortState::Contract)
            && board::target_feeds()[self.index] == Supply::HostPresence
    }

    fn identity(&self, generation: u32) -> Option<u64> {
        self.identity
            .get()
            .filter(|(attachment, _)| *attachment == generation)
            .map(|(_, ecid)| ecid)
    }

    fn keep_host_feed(&self) -> bool {
        let status = self.status.get();
        self.precharge_failed.get()
            || power_requirements(&status).keep_host_feed
            || status.command_result == CommandResult::Pending
            || self.tracker.get().holds_feed(status.generation, now_ms())
    }

    fn load(&self) -> PortDemand {
        let status = self.status.get();
        let demand = power_requirements(&status).reserve(self.demand.get());
        if let Some(setting) = self.power_policy.get().setpoint() {
            let enabled = status.enabled && (status.state != PortState::Fault || self.rearm.get());
            return demand.into_supply(enabled, power::supplied(setting).cost_mw());
        }
        if let PowerCycle::Starting { mw, .. } = self.power_cycle.get()
            && mw > 0
        {
            return power::cycling(demand, mw);
        }
        demand
    }

    fn snapshot(&self) -> PortStatus {
        let status = self.status.get();
        let grant = self.grant.get();
        let demand = self.load();
        let view = self
            .report
            .get()
            .filter(|entry| entry.generation == status.generation);
        PortStatus {
            power_policy: self.power_policy.get(),
            // The allocator still counts a waiting supply, to make room for it.
            reserved_mw: if status.state == PortState::WaitingPower {
                0
            } else {
                demand
                    .reserved_mw(matches!(grant.share, Share::External { .. }))
                    .max(demand.priority_mw.min(grant.budget_mw()))
            },
            vbus_mv: self.vbus.get().mv,
            vbus_ok: {
                let (supply, millivolts) = self.expected.get();
                let mv = self.vbus.get().mv;
                if status.state == PortState::Supplying {
                    power::regulating(millivolts, mv)
                } else {
                    power::holds(supply, millivolts, mv)
                }
            },
            faults: self.pins.get(),
            link: self.link.get(),
            observed: view.map(|entry| entry.observed),
            ecid: self.identity(status.generation),
            restore_access: view.map(|entry| entry.restore_access).unwrap_or_default(),
            fetch: view
                .and_then(|entry| entry.fetch)
                .map(|percent| percent.min(100)),
            request: self.tracker.get().request(),
            ..status
        }
    }
}

pub struct Ports {
    ports: [Shared; PORT_COUNT],
    supply: Cell<Supply>,
    stage_mw: Cell<u32>,
    next_reoffer: Cell<Instant>,
    rail: RefCell<HostRail>,
    input: RefCell<Recorder>,
    captured: Signal<NoopRawMutex, ()>,
    timeline: RefCell<Timeline>,
}

impl Ports {
    /// Ports start with these policies. A supply waits for power like any other.
    pub fn new(policies: [PowerPolicy; PORT_COUNT]) -> Self {
        let ports = core::array::from_fn(|index| Shared {
            index,
            power_policy: Cell::new(policies[index]),
            awaiting_input: Cell::new(policies[index].setpoint().is_some()),
            ..Shared::default()
        });
        for port in &ports {
            port.update(|status| {
                status.enabled = true;
                status.generation = RoscRng.next_u32();
            });
        }
        Self {
            ports,
            supply: Cell::default(),
            stage_mw: Cell::new(0),
            next_reoffer: Cell::new(Instant::MIN),
            rail: RefCell::default(),
            input: RefCell::default(),
            captured: Signal::new(),
            timeline: RefCell::default(),
        }
    }

    /// Wake the port task only on a change of fault or voltage range. The transition
    /// monitor needs every conversion.
    pub fn sample(&self, index: usize, vbus: Option<u16>, pins: PortFaults) {
        let port = &self.ports[index];
        let before = port.vbus.get();
        let (supply, millivolts) = port.expected.get();
        let class = |mv: Option<u16>| {
            (
                mv.is_none(),
                power::safe_zero(mv),
                power::holds(supply, millivolts, mv),
            )
        };
        let clear = PortFaults {
            power: false,
            cc: false,
        };
        let pins_before = port.pins.replace(Some(pins));
        let tripped = pins_before != Some(pins);
        let at = Instant::now();
        port.vbus.set(Reading {
            mv: vbus,
            conversion: before.conversion.wrapping_add(1),
            at,
        });
        self.record(&port.recorder, at, vbus);
        port.converted.signal(());
        if tripped || class(before.mv) != class(vbus) {
            port.wake.signal(());
        }
        if pins_before.unwrap_or(clear) != pins {
            log!(Info, port index, "{pins}");
        }
        self.report_short(port);
    }

    /// The trip interrupt has already opened this port's external switch. Wake its task,
    /// which holds the port off, and keep the readings around the trip.
    fn report_short(&self, port: &Shared) {
        let Some(trip::Report { trip, at_us, mv }) = trip::report(port.index) else {
            return;
        };
        port.wake.signal(());
        port.recorder.borrow_mut().capture(at_us);
        log!(
            Warning,
            port port.index,
            "external switch opened: VBUS {}, under {}V for {}ms{}",
            iasis_protocol::Reading(mv, "mV"),
            Milli(short::FLOOR_MV.into()),
            Milli(trip.low_us as u32),
            if trip.starting { " since it closed" } else { "" }
        );
    }

    /// Judge the rail behind the host-powered ports, after sampling all of them. A port's
    /// switch opens here, so a busy I²C bus can't keep the rail low. `withdrawn` stops its
    /// task, then [`Port::waiting`] keeps it off host power.
    pub fn sample_rail(&self, limiting: bool) {
        let feeds = board::target_feeds();
        let loads = core::array::from_fn(|index| {
            let port = &self.ports[index];
            let status = port.status.get();
            Load {
                on: feeds[index] == Supply::HostPresence,
                present: status.orientation.is_some() || status.state == PortState::Discharging,
                vbus_mv: port.vbus.get().mv,
                limited: port.pins.get().is_some_and(|pins| pins.power),
                protected: power_requirements(&status).protect_contract,
            }
        });
        let change = self.rail.borrow_mut().take(now_ms(), limiting, loads);
        match change {
            Some(Change::Shed {
                port: index,
                rail_mv,
            }) => {
                board::open_host_switch(index);
                let port = &self.ports[index];
                log!(
                    Warning,
                    port index,
                    "host power cut, host eFuse fault pin asserted with the host rail about {}V",
                    Milli(rail_mv.into())
                );
                // A port that was already stopping has another reason to be off.
                if port.withdrawn.get() || !port.status.get().enabled {
                    self.rail.borrow_mut().forget(index);
                }
                port.recorder
                    .borrow_mut()
                    .capture(Instant::now().as_micros());
                port.withdrawn.set(true);
                port.wake.signal(());
            }
            Some(Change::Retry(index)) => {
                log!(Info, port index, "can try host power again");
                self.ports[index].wake.signal(());
            }
            None => {}
        }
    }

    /// Host power hasn't carried every device yet.
    pub fn host_power_short(&self) -> bool {
        self.rail.borrow().short()
    }

    /// Record the power input's voltage.
    pub fn sample_input(&self, at: Instant, mv: Option<u16>) {
        self.record(&self.input, at, mv);
    }

    fn record(&self, recorder: &RefCell<Recorder>, at: Instant, mv: Option<u16>) {
        if recorder.borrow_mut().take(at.as_micros(), mv) {
            self.captured.signal(());
        }
    }

    pub fn capture_input(&self) {
        if !self.input.borrow_mut().capture(Instant::now().as_micros()) {
            log!(
                Info,
                "power input voltage not captured, less than 5s after the last"
            );
        }
    }

    /// Log captured readings a line at a time, between other tasks' work.
    pub async fn log_captures(&self) -> ! {
        loop {
            self.captured.wait().await;
            for port in &self.ports {
                log_capture(&port.recorder, port.index).await;
            }
            log_capture(&self.input, log::HUB).await;
        }
    }

    /// Add each port's latest conversion and agreement to the timeline.
    pub fn record_timeline(&self, ms: u64) {
        let ports = self.ports.each_ref();
        self.timeline.borrow_mut().push(PowerSample {
            ms,
            mv: ports.map(|port| port.vbus.get().mv),
            power: ports.map(|port| port.status.get().power()),
            current: None,
        });
    }

    pub fn timeline<'a>(&self, buffer: &'a mut [u8]) -> Result<&'a [u8], Malformed> {
        self.timeline.borrow().reply(log::boot(), buffer)
    }

    pub fn links(&self, links: Option<[Link; PORT_COUNT]>) {
        for (index, port) in self.ports.iter().enumerate() {
            port.link.set(links.map(|links| links[index]));
        }
    }

    pub fn statuses(&self) -> [PortStatus; PORT_COUNT] {
        self.ports.each_ref().map(Shared::snapshot)
    }

    pub fn loads(&self, input_mv: u16) -> [power::PortLoad; PORT_COUNT] {
        self.ports.each_ref().map(|port| {
            let status = port.status.get();
            let mut demand = port.load();
            if let Some((mw, until)) = port.requested.get()
                && Instant::now() < until
            {
                demand.requested_mw = mw;
            }
            match port.power_policy.get() {
                PowerPolicy::Automatic => {}
                PowerPolicy::Priority(watts) => {
                    demand.priority_mw = demand
                        .priority_mw
                        .max(iasis_pd::offer_budget_mw(input_mv, watts))
                }
                PowerPolicy::Limit(watts) => {
                    let limit = iasis_pd::offer_budget_mw(input_mv, watts);
                    demand.limit_mw = Some(demand.limit_mw.unwrap_or(limit).min(limit));
                }
                PowerPolicy::Supply(setpoint) => {
                    // Don't drop a supported peer on account of an impossible output.
                    demand.attached &= power::supplied(setpoint).funded(u32::MAX, input_mv);
                }
            }
            power::PortLoad {
                supply: status.supply,
                keep_host_feed: port.keep_host_feed(),
                demand,
            }
        })
    }

    pub fn grant(
        &self,
        allocation: power::Allocation,
        loads: [power::PortLoad; PORT_COUNT],
        input_mv: u16,
        unconstrained: bool,
    ) {
        self.stage_mw.set(allocation.stage_mw);
        let supply = allocation.supply();
        if self.supply.replace(supply) != supply {
            self.rail.borrow_mut().reset();
            // A port's own grant can stay the same.
            for port in &self.ports {
                port.wake.signal(());
            }
        }
        for ((port, share), load) in self.ports.iter().zip(allocation.shares).zip(loads) {
            let grant = Grant {
                supply: match share {
                    Share::Presence => Supply::HostPresence,
                    Share::External { .. } => Supply::External,
                    _ => supply,
                },
                share,
                input_mv,
                unconstrained,
            };
            // A policy can change while the latch write awaits I2C. Don't use
            // a grant computed for the previous request to withdraw a new one.
            if let Some(setting) = port.power_policy.get().setpoint()
                && port.status.get().enabled
            {
                let output = power::supplied(setting);
                let allocated = load.demand.attached
                    && load.demand.reservation == Reservation::Supply(output.cost_mw());
                let unsupported = port.status.get().state == PortState::Supplying
                    && load
                        .demand
                        .active
                        .is_some_and(|live| !live.funded(u32::MAX, input_mv));
                if !port.awaiting_input.get()
                    && (!output.funded(allocation.stage_mw, input_mv)
                        || unsupported
                        || (allocated && !output.funded(grant.budget_mw(), input_mv)))
                {
                    // Never arm a manual output for the next charger insertion.
                    port.update(|status| status.enabled = false);
                    port.rearm.set(true);
                    port.wake.signal(());
                    log!(Info, port port.index, "power supply disabled: input no longer covers the output");
                }
            }
            let before = port.grant.replace(grant);
            if before != grant {
                if share.waiting() && !before.share.waiting() {
                    log!(Info, port port.index, "waiting for its share of external power");
                }
                let path = port.status.get().supply;
                if path != Supply::Off
                    && (grant.supply != path || !grant.admitted())
                    && !port.can_keep_host_attachment(grant)
                {
                    port.withdrawn.set(true);
                }
                port.wake.signal(());
                port.reoffer.signal(());
            }
        }
    }

    /// Flash erasure is safe while no port is debouncing an attachment or powering one.
    pub fn idle(&self) -> bool {
        self.ports.iter().all(|port| {
            matches!(
                port.status.get().state,
                PortState::Disabled | PortState::WaitingPower | PortState::Unattached
            )
        })
    }

    /// Restart host-powered attachments after their current allowance expires.
    pub fn withdraw_host(&self) {
        for port in &self.ports {
            if port.status.get().supply == Supply::HostPresence {
                port.withdrawn.set(true);
                port.wake.signal(());
            }
        }
    }

    pub fn host(&self, report: Option<HostReport>, present: bool, now: u64) {
        for (index, port) in self.ports.iter().enumerate() {
            let status = port.status.get();
            if let Some(report) = report {
                let entry = iasis_firmware::host_session::entry(&report, index, &status);
                port.report.set(entry);
                if let Some(entry) = entry {
                    let known = port.identity(status.generation);
                    let ecid = entry.observed.identity(known);
                    port.identity
                        .set(ecid.map(|ecid| (status.generation, ecid)));
                    // An active cable can remain attached after its device moves. Only the
                    // new connector should retain the ECID.
                    if let Some(ecid) = ecid.filter(|_| ecid != known) {
                        for other in &self.ports {
                            if !core::ptr::eq(other, port)
                                && other.identity.get().is_some_and(|(_, held)| held == ecid)
                            {
                                other.identity.set(None);
                            }
                        }
                    }
                }
                if let Some(entry) = entry
                    && status.state != PortState::Fault
                {
                    let job = iasis_firmware::host_session::feedback(
                        port.identity(status.generation),
                        entry,
                    );
                    if status.operation != job {
                        port.update(|status| status.operation = job);
                        port.wake.signal(());
                    }
                }
            } else if !present {
                port.report.set(None);
            }
            if let PowerCycle::Starting { deadline, .. } = port.power_cycle.get()
                && now >= deadline
            {
                port.power_cycle.set(PowerCycle::Idle);
                port.update(|status| {
                    status.command_result = CommandResult::Failed(CommandError::NotReady)
                });
            }
            let mut tracker = port.tracker.get();
            tracker.update(&port.snapshot(), now);
            if tracker.request() != port.tracker.get().request() {
                port.wake.signal(());
            }
            port.tracker.set(tracker);
        }
    }

    pub fn command_pending(&self) -> bool {
        self.ports
            .iter()
            .any(|port| port.status.get().command_result == CommandResult::Pending)
    }

    fn admit_supply(
        &self,
        outputs: [Option<iasis_protocol::Setpoint>; PORT_COUNT],
    ) -> Result<(), CommandError> {
        let reserved = self.ports.each_ref().map(|port| {
            let load = port.load();
            let grant = port.grant.get();
            let held = load
                .held_mw()
                .max(load.reserved_mw(matches!(grant.share, Share::External { .. })));
            (held, load.reservation)
        });
        let result = power::admit_supply(
            outputs,
            self.ports[0].grant.get().input_mv,
            self.stage_mw.get(),
            reserved,
        );
        // Ask for smaller offers only while the host is retrying. A lost
        // connection can never leave a setpoint armed for later.
        let until = Instant::now() + Duration::from_millis(500);
        for (port, output) in self.ports.iter().zip(outputs) {
            if let Some(setpoint) = output {
                let cost = power::supplied(setpoint).cost_mw();
                let reallocating = result == Err(CommandError::ReallocatingPower);
                port.requested.set(reallocating.then_some((cost, until)));
            }
        }
        result
    }

    pub fn set_power_policy(
        &self,
        PolicyChange(policies): PolicyChange,
    ) -> Result<(), CommandError> {
        let selected = || {
            let changed = |(port, policy): (_, Option<PowerPolicy>)| Some((port, policy?));
            self.ports.iter().zip(policies).filter_map(changed)
        };
        if selected().next().is_none() || selected().any(|(_, policy)| !policy.valid()) {
            return Err(CommandError::Unsupported);
        }
        if selected().any(|(port, _)| port.power_cycle.get() != PowerCycle::Idle) {
            return Err(CommandError::Busy);
        }
        let mut outputs = [None; PORT_COUNT];
        for (port, policy) in selected() {
            if policy.setpoint().is_none() {
                continue;
            }
            let status = port.snapshot();
            if !status.can_switch(now_ms()) {
                return Err(CommandError::Busy);
            }
            if status.enabled {
                outputs[port.index] = policy.setpoint();
            }
        }
        self.admit_supply(outputs)?;
        for (port, policy) in selected() {
            let supply = policy.setpoint().is_some();
            let before = port.power_policy.replace(policy);
            port.awaiting_input.set(false);
            if supply || before.setpoint().is_some() {
                // Retry faults and cancel any automatic re-enable after Mac shutdown.
                if matches!(
                    port.status.get().state,
                    PortState::Fault | PortState::Disabled
                ) {
                    port.rearm.set(true);
                }
                port.wake.signal(());
            }
            if before != policy {
                // A limit can change the advertised profiles without changing the grant.
                port.reoffer.signal(());
                log!(Info, port port.index, "power policy: {policy}");
            }
        }
        Ok(())
    }

    pub fn command(&self, command: PortCommand) -> Option<PortStatus> {
        let port = &self.ports[command.port.index()];
        let mut status = port.status.get();
        if !request::accept(&mut status, command) {
            return None;
        }
        log!(
            Info,
            port command.port.index(),
            "command {}: {}",
            command.id,
            command.action
        );

        if matches!(
            command.action,
            PortAction::Enable(_) | PortAction::Disable | PortAction::PowerCycle
        ) && let Err(error) = request::check_power(&port.snapshot(), now_ms(), command)
        {
            status.command_result = CommandResult::Failed(error);
            port.status.set(status);
            return Some(port.snapshot());
        }
        if let PortAction::Enable(Some(setting)) = command.action
            && let Err(error) = self.admit_supply(core::array::from_fn(|index| {
                (index == port.index).then_some(setting)
            }))
        {
            status.command_result = CommandResult::Failed(error);
            port.status.set(status);
            return Some(port.snapshot());
        }
        if matches!(command.action, PortAction::Enable(_) | PortAction::Disable) {
            port.awaiting_input.set(false);
            self.rail.borrow_mut().forget(port.index);
            // Either power command supersedes an automatic shutdown hold.
            port.rearm.set(
                status.state == PortState::Disabled
                    || (status.state == PortState::Fault
                        && matches!(command.action, PortAction::Enable(_))),
            );
        }
        status.command_result = match command.action {
            PortAction::Enable(_) => {
                status.enabled = true;
                CommandResult::Complete
            }
            PortAction::Disable => {
                status.enabled = false;
                if matches!(status.state, PortState::Disabled | PortState::Fault) {
                    CommandResult::Complete
                } else {
                    CommandResult::Pending
                }
            }
            PortAction::PowerCycle => {
                port.power_cycle.set(PowerCycle::Opening);
                CommandResult::Pending
            }
            _ => match request::check_device_action(&status, command) {
                Err(error) => CommandResult::Failed(error),
                Ok(()) => {
                    port.action
                        .set(Some((command, Instant::now() + Duration::from_secs(2))));
                    port.reoffer.signal(());
                    CommandResult::Pending
                }
            },
        };
        port.status.set(status);
        port.wake.signal(());
        Some(port.snapshot())
    }

    pub async fn run(
        &self,
        io: &SharedIo,
        measured: &Cell<Measured>,
        index: usize,
        mut int: Input<'static, Async>,
    ) -> ! {
        let port = Port {
            shared: &self.ports[index],
            measured,
            next_reoffer: &self.next_reoffer,
            rail: &self.rail,
            io,
            index,
            phy: Phy::new(io, index),
            supply: Cell::new(Supply::Off),
            contract: Cell::new(None),
            enforced: Cell::new(Contract::USB_DEFAULT),
            pending: Cell::new(None),
            offering: Cell::new(None),
            sent_mw: Cell::new(None),
            contract_hold: Cell::default(),
            leave_debug_dfu: Cell::new(false),
            send_action: Signal::new(),
            transmitting: Cell::new(None),
            lowering: Cell::new(None),
            offers: Cell::new(Offers::default()),
            cable: Cell::new(Cable::Standard),
            sink: Cell::new(SinkDemand::default()),
            rejected: Cell::new(0),
            discovery: Cell::new(Discovery::START),
            quiet: Cell::new(Instant::MIN),
            fault: Cell::new(None),
            stage_on: Cell::new(false),
            booked: Cell::new(false),
            powered: Cell::new(false),
            driving: Cell::new(false),
        };
        let mut strikes = Strikes::default();
        loop {
            port.idle(&mut int).await;
            port.driving
                .set(port.shared.power_policy.get().setpoint().is_some());
            let outcome = if port.driving.get() {
                port.drive().await
            } else {
                port.attachment(&mut int).await
            };
            port.recover(outcome, &mut strikes, &mut int).await;
        }
    }
}

async fn log_capture(recorder: &RefCell<Recorder>, index: usize) {
    let what = if index == log::HUB {
        "power input"
    } else {
        "VBUS"
    };
    for number in 0.. {
        {
            let recorder = recorder.borrow();
            let Some(line) = recorder.line(number) else {
                break;
            };
            log::capture(index, format_args!("{what} {line}"));
        }
        Timer::after_millis(1).await;
    }
    recorder.borrow_mut().release();
}

pub async fn shutdown(io: &mut Io, external: bool) {
    for index in 0..PORT_COUNT {
        io.controls.external(index, false);
    }
    for index in 0..PORT_COUNT {
        if let Ok(bus) = io.port(index).await {
            let _ = phy::release(bus).await;
            if external {
                let _ = stage::off(bus).await;
            }
        }
    }
}

/// Hardware faults stay latched. Voltage, protocol and I²C failures retry after discharge.
fn holds_off(error: PortError) -> bool {
    !matches!(
        error,
        PortError::Voltage | PortError::PdTimeout | PortError::Protocol | PortError::I2c { .. }
    )
}

fn now_ms() -> u64 {
    Instant::now().as_millis()
}

struct Clock;

impl usbpd::timers::Timer for Clock {
    fn after_millis(milliseconds: u64) -> impl Future<Output = ()> {
        Timer::after_millis(milliseconds)
    }
}

struct Port<'a> {
    shared: &'a Shared,
    measured: &'a Cell<Measured>,
    next_reoffer: &'a Cell<Instant>,
    rail: &'a RefCell<HostRail>,
    io: &'a SharedIo,
    index: usize,
    phy: Phy<'a>,
    supply: Cell<Supply>,
    contract: Cell<Option<Contract>>,
    /// What the sink can draw, and the converter's limit. Without a contract, it's the port's
    /// Type-C current. Keep enforcing and funding the old limit until the sink has reduced its
    /// draw.
    enforced: Cell<Contract>,
    /// Reserve the accepted request through PS_RDY.
    pending: Cell<Option<(Contract, FixedVariableSupply)>>,
    /// Proposed capabilities, held through transmission and cleared on retry exhaustion.
    offering: Cell<Option<Offers>>,
    /// The previous offer stays reserved until the sink acknowledges its replacement.
    sent_mw: Cell<Option<u32>>,
    contract_hold: Cell<ContractHold>,
    leave_debug_dfu: Cell<bool>,
    send_action: Signal<NoopRawMutex, PortCommand>,
    transmitting: Cell<Option<PortCommand>>,
    lowering: Cell<Option<(Instant, Contract)>>,
    /// The last list actually transmitted. An unsent proposal cannot change a Request.
    offers: Cell<Offers>,
    /// What this attachment's cable said of itself. Every new attachment asks again.
    cable: Cell<Cable>,
    sink: Cell<SinkDemand>,
    rejected: Cell<u16>,
    discovery: Cell<Discovery>,
    quiet: Cell<Instant>,
    fault: Cell<Option<PortError>>,
    /// Set before converter startup and clear only after shutdown. FB/INT shares a line
    /// with the host eFuse.
    stage_on: Cell<bool>,
    /// `enforced` is reserved, from before VBUS starts until its switch opens.
    booked: Cell<bool>,
    powered: Cell<bool>,
    /// The port runs as a supply, without USB-C.
    driving: Cell<bool>,
}

impl Port<'_> {
    fn status(&self) -> PortStatus {
        self.shared.status.get()
    }

    fn update(&self, change: impl FnOnce(&mut PortStatus)) {
        self.shared.update(change);
    }

    fn fail(&self, error: PortError) {
        if self.fault.get().is_none() {
            self.fault.set(Some(error));
        }
        self.shared.wake.signal(());
    }

    fn vbus(&self) -> Option<u16> {
        self.shared.vbus.get().mv
    }

    fn operating_voltage(&self) -> u16 {
        self.contract.get().map_or(5000, |c| c.millivolts)
    }

    fn hold(&self, supply: Supply, contract: Option<Contract>) {
        self.supply.set(supply);
        self.contract.set(contract);
        self.shared.expected.set((supply, self.operating_voltage()));
    }

    fn voltage_valid(&self) -> bool {
        let (supply, millivolts) = self.shared.expected.get();
        power::holds(supply, millivolts, self.vbus())
    }

    // The ADC can see the input collapse before the supply task withdraws the grant.
    fn lost_input(&self) -> bool {
        let (supply, millivolts) = self.shared.expected.get();
        power::lost_input(supply, millivolts, self.vbus(), self.measured.get().bus_mv)
    }

    /// The shared rail has no room for this port. External power doesn't wait for it.
    fn waiting(&self) -> bool {
        self.shared.grant.get().supply == Supply::HostPresence
            && self.rail.borrow().waiting(self.index)
    }

    /// An overload on the shared rail explains this port's low voltage.
    fn rail_low(&self) -> bool {
        self.supply.get() == Supply::HostPresence
            && self.rail.borrow().explains(now_ms(), self.vbus())
    }

    fn transitioning(&self, transition: bool) {
        self.update(|status| {
            status.pd_transition = transition;
            if transition {
                status.type_c_ma = 0;
            }
        });
        self.shared.wake.signal(());
    }

    async fn attend(
        &self,
        int: &mut Input<'static, Async>,
        deadline: Option<Instant>,
    ) -> Result<(), PortError> {
        let other = async {
            select(self.shared.wake.wait(), until(deadline)).await;
        };
        self.phy.wait(int, other).await
    }

    fn stopping(&self) -> Option<End> {
        let grant = self.shared.grant.get();
        let supplied = self.supply.get() != Supply::Off;
        if !self.status().enabled {
            Some(End::Disabled)
        } else if self.shared.power_cycle.get() == PowerCycle::Opening {
            Some(End::Cycled)
        } else if self.shared.power_policy.get().setpoint().is_some() != self.driving.get() {
            Some(End::PolicyChanged)
        } else if grant.supply == Supply::Off {
            Some(End::NoSupply)
        } else if supplied
            && grant.supply != self.supply.get()
            && !self.shared.can_keep_host_attachment(grant)
        {
            Some(End::SupplyChanged)
        } else if supplied && !grant.admitted() {
            Some(End::Unfunded)
        } else if self.shared.withdrawn.get() {
            Some(End::Withdrawn)
        } else {
            None
        }
    }

    fn pins(&self) -> Result<(), PortError> {
        if self.vbus().is_none() {
            return Err(PortError::Adc);
        }
        if trip::tripped(self.index) {
            return Err(PortError::Short);
        }
        let Some(pins) = self.shared.pins.get() else {
            return Ok(());
        };
        // On host power the eFuse limits current and blocks reverse current. Judge VBUS
        // at the connector even while the isolated converter is starting.
        let power = pins.power && self.supply.get() == Supply::External && self.stage_on.get();
        if pins.cc || power {
            return Err(PortError::PortProtection {
                pins: PortFaults { cc: pins.cc, power },
                converter_status: None,
            });
        }
        Ok(())
    }

    /// Existing commitments remain funded until the sink accepts a lower offer.
    fn funding(&self) -> Funding {
        let grant = self.shared.grant.get();
        match self.supply.get() {
            Supply::HostPresence => Funding::Host,
            _ => Funding::External {
                budget_mw: grant.budget_mw().max(
                    power_requirements(&self.status())
                        .reserve(self.demand())
                        .held_mw(),
                ),
                input_mv: grant.input_mv,
            },
        }
    }

    fn offering_mw(&self) -> u32 {
        self.offering.get().map_or(0, |offers| offers.cost_mw())
    }

    fn current_offers(&self) -> Offers {
        let grant = self.shared.grant.get();
        match self.supply.get() {
            Supply::External => {
                let limit = match self.shared.power_policy.get() {
                    PowerPolicy::Limit(watts) => Some(watts),
                    _ => None,
                };
                let available = grant.share.offers(
                    grant.input_mv,
                    grant.unconstrained,
                    self.cable.get(),
                    limit,
                    self.status().type_c_ma,
                );
                let protected = self
                    .contract
                    .get()
                    .filter(|_| power_requirements(&self.status()).protect_contract);
                iasis_pd::advertisement(available, self.offers.get(), protected, self.funding())
            }
            Supply::HostPresence => iasis_pd::host_offers(),
            Supply::Off => Offers::default(),
        }
    }

    // Even a larger offer can make sinks drop to 5 V and return charge to the
    // shared input. Keep peer updates out of the follow-up negotiation too.
    fn defer_reoffers(&self) {
        self.next_reoffer.set(Instant::now() + REOFFER_SPACING);
    }

    fn publish(&self) {
        let mut hold = self.contract_hold.get();
        // A sink that stops acknowledging offers can't claim more than its contract, because
        // every Request is checked against the grant. Its old offer mustn't hold back a peer.
        let unanswered = self.contract.get().is_some() && self.offering.get().is_none();
        hold.update(
            unanswered || power_requirements(&self.status()).protect_contract,
            self.sent_mw.get().unwrap_or(0),
            self.offering_mw(),
            self.shared.grant.get().budget_mw(),
        );
        self.contract_hold.set(hold);
        self.shared.demand.set(self.demand());
    }

    fn demand(&self) -> PortDemand {
        let status = self.status();
        let attached = status.enabled
            && (status.orientation.is_some() || self.driving.get())
            && !matches!(status.state, PortState::Fault | PortState::Discharging);
        // Keep budgeting for a withdrawn port until its switch opens.
        let external = self.booked.get() && self.supply.get() == Supply::External;
        // Reserve increases immediately. A reduction can fund a future start only
        // once Accept is acknowledged and the transition has begun.
        let pending = match self.pending.get() {
            Some((target, _))
                if status.pd_transition || target.cost_mw() > self.enforced.get().cost_mw() =>
            {
                Some(target)
            }
            _ => self.lowering.get().map(|(_, target)| target),
        };
        PortDemand {
            attached,
            cable: self.cable.get(),
            priority_mw: 0,
            requested_mw: 0,
            limit_mw: None,
            active: external.then(|| self.enforced.get()),
            pending: pending.filter(|_| external),
            advertised_mw: if external {
                self.sent_mw.get().unwrap_or(0)
            } else {
                0
            },
            offering_mw: if external { self.offering_mw() } else { 0 },
            demand: if external && self.contract.get().is_some() {
                self.sink.get().state()
            } else if status.state == PortState::Ready && self.quiet.get().elapsed() >= PD_SILENT {
                DemandState::Silent
            } else {
                DemandState::Unknown
            },
            reservation: if self.driving.get() && external {
                Reservation::Supply(self.enforced.get().cost_mw())
            } else if self.contract_hold.get().active() {
                Reservation::Contract
            } else {
                Reservation::Offers
            },
        }
    }

    /// Reserve a higher Type-C current before advertising it on CC.
    fn book(&self) {
        self.enforced.set(self.shared.grant.get().start());
        self.booked.set(true);
        self.publish();
    }

    /// Close the external switch and give its output the starting allowance.
    fn connect(&self, io: &mut Io) {
        trip::closing(self.index);
        io.controls.external(self.index, true);
    }

    /// Check the grant and close the switch without yielding to the allocator.
    fn close(&self, io: &mut Io) -> bool {
        let grant = self.shared.grant.get();
        let start = self.enforced.get();
        if self.stopping().is_some()
            || trip::tripped(self.index)
            || !grant.admitted()
            || (grant.supply == Supply::External
                && !start.permitted(grant.budget_mw(), grant.input_mv))
        {
            return false;
        }
        self.powered.set(true);
        if grant.supply == Supply::External {
            self.connect(io);
            self.update(|status| status.type_c_ma = start.limit_ma);
            let current = Milli(start.limit_ma.into());
            log!(Info, port self.index, "allowing {current}A at 5V without a contract");
        } else {
            io.controls.target(self.index, grant.supply);
        }
        true
    }

    /// The Type-C current to advertise next, unless a contract is in charge of the limit.
    fn next_type_c(&self) -> Option<Contract> {
        let grant = self.shared.grant.get();
        let advertised = self
            .lowering
            .get()
            .map_or(self.enforced.get(), |(_, target)| target);
        (self.supply.get() == Supply::External
            && grant.admitted()
            && self.contract.get().is_none()
            && self.pending.get().is_none()
            && !self.status().pd_transition
            && grant.start().limit_ma != advertised.limit_ma)
            .then(|| grant.start())
    }

    /// Follow the grant without interrupting VBUS. The converter limit rises before Rp and
    /// falls after it, since a sink has tSinkAdj (60 ms) to follow a lower current.
    async fn update_type_c(&self) -> Result<(), PortError> {
        let mut io = self.io.lock().await;
        let bus = io.port(self.index).await?;
        // A Request or Hard Reset can arrive before the bus is free.
        let Some(target) = self.next_type_c() else {
            return Ok(());
        };
        let milliamps = target.limit_ma;
        if self.powered.get() && milliamps < self.enforced.get().limit_ma {
            self.lowering
                .set(Some((Instant::now() + SINK_SETTLE, target)));
        } else {
            self.lowering.set(None);
            self.book();
            stage::set_limit(bus, milliamps).await?;
        }
        drop(io);
        self.phy.set_current(milliamps).await?;
        if self.powered.get() {
            self.update(|status| {
                if status.contract_mv == 0 && !status.pd_transition {
                    status.type_c_ma = milliamps;
                }
            });
            let current = Milli(milliamps.into());
            log!(Info, port self.index, "allowing {current}A at 5V without a contract");
        }
        Ok(())
    }

    async fn vbus_within(&self, limit: Duration, reached: impl Fn(Option<u16>) -> bool) -> bool {
        let deadline = Instant::now() + limit;
        self.shared.converted.reset();
        loop {
            if with_deadline(deadline, self.shared.converted.wait())
                .await
                .is_err()
            {
                return false;
            }
            if reached(self.vbus()) {
                return true;
            }
        }
    }

    /// Use Rp alone to detect a waiting target. A disabled port must remove the
    /// controller's reset-default Rd or a dual-role target can drive VBUS.
    async fn idle(&self, int: &mut Input<'static, Async>) {
        let mut watch = Watch::Unset;
        let mut open_since = None;
        loop {
            let enabled = self.status().enabled;
            if enabled && self.shared.grant.get().supply != Supply::Off {
                return;
            }
            self.update(|status| {
                status.state = if enabled {
                    PortState::WaitingPower
                } else {
                    PortState::Disabled
                };
                status.orientation = match watch {
                    Watch::Holding(orientation) => Some(orientation),
                    _ => None,
                };
                if !enabled && status.command_result == CommandResult::Pending {
                    // Losing input during a manual cycle also leaves the output disabled.
                    status.command_result = match self.shared.power_cycle.take() {
                        PowerCycle::Idle => CommandResult::Complete,
                        _ => CommandResult::Failed(CommandError::NotReady),
                    };
                }
            });
            if !enabled {
                if watch != Watch::Released {
                    let released = match self.io.lock().await.port(self.index).await {
                        Ok(bus) => phy::release(bus).await.is_ok(),
                        Err(_) => false,
                    };
                    watch = if released {
                        Watch::Released
                    } else {
                        Watch::Unset
                    };
                }
                self.shared.wake.wait().await;
                continue;
            }
            if matches!(watch, Watch::Unset | Watch::Released) {
                if self.phy.init().await.is_err() || self.phy.toggle().await.is_err() {
                    watch = Watch::Unset;
                    self.shared.wake.wait().await;
                    continue;
                }
                watch = Watch::Looking;
                open_since = None;
            }
            let detached = open_since.map(|since| Instant::from_millis(since) + CC_DEBOUNCE);
            if self.attend(int, detached).await.is_err() {
                watch = Watch::Unset;
                continue;
            }
            match watch {
                Watch::Looking => {
                    if let Some(orientation) = self.phy.toggled() {
                        watch = match self.phy.attach(orientation).await {
                            Ok(()) => Watch::Holding(orientation),
                            Err(_) => Watch::Unset,
                        };
                    }
                }
                Watch::Holding(_) => {
                    if power::cc_detached(
                        &mut open_since,
                        self.phy.cc_open(),
                        now_ms(),
                        CC_DEBOUNCE.as_millis(),
                    ) {
                        open_since = None;
                        watch = match self.phy.toggle().await {
                            Ok(()) => Watch::Looking,
                            Err(_) => Watch::Unset,
                        };
                    }
                }
                Watch::Unset | Watch::Released => {}
            }
        }
    }

    /// Record a new CC attachment before asking for power.
    fn begin(&self, orientation: Orientation) {
        self.shared.precharge_failed.set(false);
        let generation = self.status().generation.wrapping_add(1);
        log!(
            Info,
            port self.index,
            "attachment {generation}: Rd on {orientation}"
        );
        self.update(|status| {
            status.orientation = Some(orientation);
            status.generation = generation;
            status.attached_ms = now_ms() as u32;
            status.state = PortState::Debouncing;
        });
        self.publish();
    }

    async fn prepare_stage(
        &self,
        io: &mut Io,
        stage: &mut StageStart,
        milliamps: u16,
    ) -> Result<(), PortError> {
        if stage.due().is_none_or(|at| Instant::now() < at) {
            return Ok(());
        }
        let bus = io.port(self.index).await?;
        *stage = match stage {
            StageStart::Off => {
                stage::off(bus).await?;
                StageStart::Resting(Instant::now() + STAGE_REST)
            }
            StageStart::Resting(_) => {
                self.stage_on.set(true);
                stage::five_volts(bus, milliamps).await?;
                StageStart::Settling(Instant::now() + Duration::from_millis(20))
            }
            StageStart::Settling(_) => {
                stage::check_status(bus).await?;
                StageStart::Ready
            }
            StageStart::Ready => return Ok(()),
        };
        Ok(())
    }

    async fn attachment(&self, int: &mut Input<'static, Async>) -> Result<End, PortError> {
        self.cable.set(Cable::Standard);
        self.shared.withdrawn.set(false);
        self.leave_debug_dfu.set(false);
        self.hold(Supply::Off, None);
        let id = self.phy.init().await?;
        self.update(|status| {
            status.fusb_device_id = Some(id);
            status.state = PortState::Unattached;
        });
        self.phy.toggle().await?;
        let orientation = loop {
            if let Some(end) = self.stopping() {
                return Ok(end);
            }
            self.attend(int, None).await?;
            if let Some(orientation) = self.phy.toggled() {
                break orientation;
            }
        };

        // Debounce Rd for tCCDebounce and verify vSafe0V before enabling VBUS.
        self.phy.attach(orientation).await?;
        self.begin(orientation);
        let debounced = Instant::now() + CC_DEBOUNCE;
        let mut bleed_until = Instant::now() + BLEED;
        let mut stage = StageStart::Off;
        let mut next = None;
        loop {
            self.attend(int, next.take()).await?;
            if let Some(end) = self.stopping() {
                return Ok(end);
            }
            if self.phy.cc_open() {
                return Ok(End::Debouncing);
            }
            self.pins()?;
            // A recently disconnected sink can leave charge on VBUS. Stop bleeding after
            // BLEED in case an external source is driving it.
            let quiet = power::safe_zero(self.vbus());
            let mut io = self.io.lock().await;
            let bleeding = !quiet && Instant::now() < bleed_until;
            io.discharge(self.index, bleeding).await?;
            if bleeding {
                sooner(&mut next, bleed_until);
            }
            let grant = self.shared.grant.get();
            if !grant.admitted() || self.waiting() {
                // Flash can be erased while a port shows as waiting, so it can't be bleeding.
                if Instant::now() < bleed_until {
                    sooner(&mut next, bleed_until);
                } else {
                    self.update(|status| {
                        status.state = if grant.share == Share::Settling {
                            PortState::Starting
                        } else {
                            PortState::WaitingPower
                        };
                        status.error = None;
                        status.fault_sample = None;
                    });
                }
                continue;
            }
            if let Some(end) = self.stopping() {
                return Ok(end);
            }
            if self.supply.get() == Supply::Off && Instant::now() >= bleed_until {
                // Flash erasure must wait while the connector can discharge again.
                self.update(|status| status.state = PortState::Starting);
                bleed_until = Instant::now() + BLEED;
                next = Some(Instant::now());
                continue;
            }
            let supply = grant.supply;
            if self.supply.get() == Supply::Off {
                if supply == Supply::External {
                    self.rail.borrow_mut().forget(self.index);
                }
                self.hold(supply, None);
                self.book();
                self.update(|status| status.supply = supply);
            }
            let start_ma = self.enforced.get().limit_ma;
            if supply == Supply::External {
                self.prepare_stage(&mut io, &mut stage, start_ma).await?;
            }
            drop(io);
            // Some sinks read Rp as soon as VBUS starts.
            self.phy.set_current(start_ma).await?;
            let stage_due = stage.due().filter(|_| supply == Supply::External);
            if let Some(due) = stage_due {
                sooner(&mut next, due);
            }
            if Instant::now() < debounced {
                sooner(&mut next, debounced);
            } else if quiet && stage_due.is_none() {
                // A peer can free more current while the converter is starting.
                if self.next_type_c().is_some() {
                    self.update_type_c().await?;
                }
                break;
            }
        }
        if !self.phy.is_rd().await? {
            return Ok(End::NotRd);
        }

        {
            let mut io = self.io.lock().await;
            io.discharge(self.index, false).await?;
            io.controls
                .orientation(self.index, orientation == Orientation::Cc1);
            if !self.close(&mut io) {
                return Ok(self.stopping().unwrap_or(End::NotEnabled));
            }
        }
        self.update(|status| status.state = PortState::Starting);
        let deadline = Instant::now() + VBUS_ON;
        while !self.voltage_valid() {
            self.attend(int, Some(deadline)).await?;
            if let Some(end) = self.stopping() {
                return Ok(end);
            }
            if self.phy.cc_open() {
                return Ok(End::CcOpen(When::Starting));
            }
            self.pins()?;
            if Instant::now() >= deadline {
                return Err(PortError::Voltage);
            }
        }
        // Check faults and detach before polling discovery or starting PD.
        self.send_action.reset();
        match select4(
            self.supervise(),
            self.run_pd(orientation),
            self.phy.run(int),
            self.send_actions(),
        )
        .await
        {
            Either4::First(result) | Either4::Second(result) => result,
            Either4::Third(error) | Either4::Fourth(error) => Err(error),
        }
    }

    fn complete_cycle(&self) {
        if matches!(self.shared.power_cycle.get(), PowerCycle::Starting { .. }) {
            self.shared.power_cycle.set(PowerCycle::Idle);
            self.update(|status| status.command_result = CommandResult::Complete);
        }
    }

    fn ready(&self) {
        self.quiet.set(Instant::now());
        self.complete_cycle();
        self.update(|status| {
            status.state = PortState::Ready;
            status.error = None;
            status.fault_sample = None;
        });
        self.shared.wake.signal(());
    }

    async fn run_pd(&self, orientation: Orientation) -> Result<End, PortError> {
        // Type-C 4.5.2.2.9.1. A host-powered USB connection can be usable
        // below vSafe5V. Allow it to run and to move to PD IN, but do not
        // initiate even SOP' discovery until the connector reaches vSafe5V.
        if !power::safe_five(self.vbus()) {
            self.ready();
            while self.phy.cc_open() || !power::safe_five(self.vbus()) || !self.voltage_valid() {
                self.shared.converted.wait().await;
            }
            self.update(|status| status.state = PortState::Starting);
        }
        let marker = self.phy.identify_cable(orientation).await?;
        self.update(|status| status.cable = Some(marker));
        let found = match marker {
            CableMarker::Absent => None,
            CableMarker::Silent => Some("didn't answer, keeping 3 A"),
            CableMarker::Unidentified => Some("gave no identity, keeping 3 A"),
            CableMarker::Identity(identity) => {
                self.cable.set(identity.into());
                Some(match self.cable.get() {
                    Cable::Standard => "doesn't qualify for 5 A, keeping 3 A",
                    Cable::FiveAmp => "identified a 5 A cable",
                })
            }
        };
        if let Some(found) = found {
            log!(Info, port self.index, "cable marker {found}");
        }
        if self.supply.get() == Supply::External && self.cable.get() == Cable::FiveAmp {
            // Size the first offer for the cable rather than raising it once a contract settles.
            let before = self.shared.grant.get();
            self.publish();
            let deadline = Instant::now() + CABLE_GRANT;
            while self.shared.grant.get() == before && Instant::now() < deadline {
                select(self.shared.reoffer.wait(), Timer::at(deadline)).await;
            }
        }
        // Supervision owns the deadlines. A short dip or CC opening can still recover.
        while self.phy.cc_open() || !self.voltage_valid() {
            self.shared.converted.wait().await;
        }
        if let Some(end) = self.stopping() {
            return Ok(end);
        }
        self.pins()?;
        self.offering.set(Some(self.current_offers()));
        self.reset_debug_discovery();
        self.ready();
        let policy = Policy {
            port: self,
            candidate: None,
            ask_due: Instant::MIN,
            question: Some(Question::Capabilities),
        };
        let driver = PdPhy {
            phy: &self.phy,
            offering: &self.offering,
            offers: &self.offers,
            sent_mw: &self.sent_mw,
            repeating: false,
            blocked: 0,
        };
        let mut source = Source::<_, Clock, _>::new(driver, policy, false)
            .with_revision(SpecificationRevision::R2_0);
        match source.run().await {
            Ok(_) => log!(Info, port self.index, "PD engine finished"),
            Err(usbpd::source::policy_engine::Error::PortPartnerUnresponsive) => {
                log!(Info, port self.index, "PD engine stopped: power change failed");
            }
            Err(usbpd::source::policy_engine::Error::ReconnectionRequired) => {
                log!(Info, port self.index, "PD engine stopped: error recovery");
            }
            Err(usbpd::source::policy_engine::Error::Protocol(error)) => {
                log!(Info, port self.index, "PD engine stopped: {error}");
            }
        }
        Err(self.fault.take().unwrap_or(PortError::PdTimeout))
    }

    /// Switch at the existing 5 V before publishing any offers funded by the supply.
    async fn promote(
        &self,
        stage: &mut StageStart,
        next: &mut Option<Instant>,
    ) -> Result<(), PortError> {
        let eligible = || {
            self.shared
                .can_keep_host_attachment(self.shared.grant.get())
                && !self.shared.keep_host_feed()
                && !self.shared.withdrawn.get()
        };
        let power_fault = || self.shared.pins.get().is_some_and(|pins| pins.power);
        if !eligible() || power_fault() {
            // An isolated converter that is already off continues to discharge.
            if matches!(stage, StageStart::Settling(_) | StageStart::Ready) {
                let mut io = self.io.lock().await;
                if power_fault()
                    && self.stage_on.get()
                    && io.controls.shift & crate::outputs::PORT_STAGES_OFF == 0
                {
                    stage::check_status(io.port(self.index).await?).await?;
                }
                self.stop_stage(&mut io).await?;
                *stage = StageStart::Off;
            }
            return Ok(());
        }
        let idle = || {
            !self.status().pd_transition
                && self.pending.get().is_none()
                && self.powered.get()
                && self.voltage_valid()
                && !self.phy.cc_open()
        };
        if !idle() {
            return Ok(());
        }
        if let Some(due) = stage.due()
            && due > Instant::now()
        {
            sooner(next, due);
            return Ok(());
        }
        let mut io = self.io.lock().await;
        let can_switch = || {
            eligible()
                && idle()
                && self.stopping().is_none()
                && self
                    .shared
                    .pins
                    .get()
                    .is_some_and(|pins| !pins.cc && !pins.power)
        };
        if !can_switch() {
            return Ok(());
        }
        let start_ma = Contract::USB_DEFAULT.limit_ma;
        self.prepare_stage(&mut io, stage, start_ma).await?;
        if let Some(due) = stage.due() {
            sooner(next, due);
        } else {
            stage::check_five_volts(io.port(self.index).await?).await?;
            if !can_switch() {
                return Ok(());
            }
            self.connect(&mut io);
            self.hold(Supply::External, self.contract.get());
            self.update(|status| {
                status.supply = Supply::External;
                if self.contract.get().is_none() {
                    status.type_c_ma = start_ma;
                }
            });
            self.rail.borrow_mut().forget(self.index);
            self.publish();
            self.shared.reoffer.signal(());
            self.shared.wake.signal(());
            log!(Info, port self.index, "switched from host to external power at 5V");
        }
        Ok(())
    }

    /// Monitor faults, detach and deadlines alongside the PD engine.
    async fn supervise(&self) -> Result<End, PortError> {
        let mut out_of_range = OutOfRange::default();
        let mut stage = StageStart::Off;
        loop {
            let supply = self.supply.get();
            if let Some(error) = self.phy.failure().or(self.fault.take()) {
                return Err(error);
            }
            self.pins()?;
            if self.debug_usb_held() {
                return Ok(End::DebugUsbHeld);
            }
            if let Some(end) = self.stopping() {
                return Ok(end);
            }
            if !self.shared.grant.get().admitted() {
                return Ok(End::Unfunded);
            }
            let now = Instant::now();
            let status = self.status();
            let transition = status.pd_transition;
            let mut next = self.phy.cc_open_since().map(|since| since + DISCONNECT);
            if let Some(deadline) = next {
                if transition {
                    return Ok(End::CcOpen(When::Transition));
                }
                if now >= deadline {
                    return Ok(End::CcOpen(When::Attached));
                }
            }
            let in_range = transition || self.voltage_valid();
            if out_of_range.take(now.as_micros(), supply, in_range, self.rail_low()) {
                return Err(PortError::Voltage);
            }
            if let Some(due) = out_of_range.due(supply) {
                sooner(&mut next, Instant::from_micros(due));
            }
            // Let discovery finish before changing Rp or promoting a host-powered port.
            if status.state == PortState::Starting {
                select3(self.phy.changed(), self.shared.wake.wait(), until(next)).await;
                continue;
            }
            if !transition
                && let Some((due, target)) = self.lowering.get()
                && now >= due
            {
                self.apply_limit(target).await?;
                self.lowering.set(None);
            }
            if self.next_type_c().is_some() {
                self.update_type_c().await?;
            }
            let pd_silent_at = self.debug_silence_deadline();
            self.update(|status| {
                status.debug_usb_mapped = self.phy.reported_mapping();
                status.pd_source_pdos = self.offers.get().raw();
                status.pd_write_retries = self.phy.retries();
                (status.hard_resets_sent, status.hard_resets_received) = self.phy.hard_resets();
                status.requests_rejected = self.rejected.get();
            });
            self.publish();

            if supply == Supply::HostPresence
                && let Err(error) = self.promote(&mut stage, &mut next).await
            {
                self.shared.precharge_failed.set(true);
                log!(Warning, port self.index, "keeping host power after converter failed: {error}");
                if let Err(error) = self.stop_stage(&mut *self.io.lock().await).await {
                    log!(Error, port self.index, "isolated stage shutdown failed: {error}");
                }
                stage = StageStart::Off;
            }
            if let Some((_, deadline)) = self.shared.action.get() {
                if now >= deadline {
                    self.shared.action.take();
                    self.update(|status| {
                        status.command_result = CommandResult::Failed(CommandError::NotReady)
                    });
                    self.shared.reoffer.signal(());
                } else {
                    sooner(&mut next, deadline);
                }
            }
            if let Some((due, _)) = self.lowering.get().filter(|_| !transition) {
                sooner(&mut next, due);
            }
            if let Some(at) = pd_silent_at.filter(|&at| Instant::now() < at) {
                sooner(&mut next, at);
            }
            select3(self.phy.changed(), self.shared.wake.wait(), until(next)).await;
        }
    }

    fn accept(&self, request: FixedVariableSupply) -> bool {
        if let Some(end) = self.stopping() {
            log!(Info, port self.index, "rejecting Request: {end}");
            return false;
        }
        if !self.powered.get() {
            log!(Info, port self.index, "rejecting Request: VBUS is off");
            return false;
        }
        let keep_mv = power_requirements(&self.status())
            .protect_contract
            .then(|| self.operating_voltage());
        match iasis_pd::evaluate(&self.offers.get(), request, self.funding(), keep_mv) {
            Ok(target) => {
                if self.contract.get() != Some(target) {
                    self.defer_reoffers();
                }
                self.pending.set(Some((target, request)));
                self.publish();
                true
            }
            Err(refusal) => {
                log!(Info, port self.index, "rejecting Request: {}", refusal.text());
                false
            }
        }
    }

    async fn transition(&self) -> Result<(), PortError> {
        let (target, request) = self.pending.get().ok_or(PortError::Protocol)?;
        self.transitioning(true);
        let result = self.change_rail(target).await;
        if result.is_ok() {
            if self.contract.get().is_none() && self.status().debug_actions == DebugActions::Silent
            {
                self.reset_debug_discovery();
            }
            self.pending.set(None);
            let mut sink = self.sink.get();
            sink.accept(&self.offers.get(), request);
            self.sink.set(sink);
            self.hold(self.supply.get(), Some(target));
            log!(
                Info,
                port self.index,
                "contract {}V {}A, limit {}A",
                Milli(target.millivolts.into()),
                Milli(target.operating_ma.into()),
                Milli(target.limit_ma.into())
            );
            self.update(|status| {
                status.pd_request = Some(request.0);
                status.contract_mv = target.millivolts;
                status.contract_ma = target.operating_ma;
                status.state = PortState::Contract;
            });
        }
        self.transitioning(false);
        self.publish();
        result
    }

    async fn apply_limit(&self, target: Contract) -> Result<(), PortError> {
        if iasis_pd::nominal_limit_ma(target.limit_ma)
            != iasis_pd::nominal_limit_ma(self.enforced.get().limit_ma)
        {
            let mut io = self.io.lock().await;
            stage::set_limit(io.port(self.index).await?, target.limit_ma).await?;
            drop(io);
            let limit = Milli(iasis_pd::nominal_limit_ma(target.limit_ma).into());
            log!(Info, port self.index, "converter current limit {limit}A");
        }
        self.enforced.set(target);
        Ok(())
    }

    async fn change_rail(&self, target: Contract) -> Result<(), PortError> {
        Timer::after(SOURCE_TRANSITION).await;
        // A contract doesn't change the host rail. `supervise` judges its voltage.
        if self.supply.get() == Supply::HostPresence {
            return Ok(());
        }
        let from_mv = self.operating_voltage();
        if target.millivolts == from_mv {
            let old_ma = self.enforced.get().limit_ma;
            if target.limit_ma < old_ma {
                self.lowering
                    .set(Some((Instant::now() + SINK_SETTLE, target)));
            } else {
                self.lowering.set(None);
                self.apply_limit(target).await?;
            }
            return Ok(());
        }

        log!(
            Info,
            port self.index,
            "changing VBUS from {} to {}V",
            Milli(from_mv.into()),
            Milli(target.millivolts.into())
        );
        if target.millivolts > 5000 {
            // Raise the switch's overvoltage threshold before increasing VBUS.
            let mut io = self.io.lock().await;
            io.high_voltage(self.index, true).await?;
        }
        {
            let mut io = self.io.lock().await;
            let bus = io.port(self.index).await?;
            stage::set_contract(bus, target.millivolts, target.limit_ma).await?;
        }
        // Only fresh ADC conversions can qualify the new rail. The slew may cross both
        // contracts' vSrcValid bands (USB PD §4.1.2.1).
        let window = |(low, high): (u16, u16)| (u32::from(low), u32::from(high));
        let from = window(iasis_pd::valid_window(from_mv));
        let to = window(iasis_pd::valid_window(target.millivolts));
        let mut settle = Settle::new(
            self.shared.vbus.get().conversion,
            (from.0.min(to.0), from.1.max(to.1)),
            window(iasis_pd::voltage_window(target.millivolts)),
            STABLE.as_micros(),
        );
        let deadline = Instant::now() + SETTLE;
        loop {
            if with_deadline(deadline, self.shared.converted.wait())
                .await
                .is_err()
            {
                log!(
                    Info,
                    port self.index,
                    "VBUS not confirmed stable at {}V within {}ms",
                    Milli(target.millivolts.into()),
                    SETTLE.as_millis()
                );
                return Err(PortError::PdTimeout);
            }
            let reading = self.shared.vbus.get();
            match settle.take(
                reading.conversion,
                reading.at.as_micros(),
                reading.mv.map(u32::from),
            ) {
                Settling::Stable => break,
                Settling::Excursion => return Err(PortError::Voltage),
                Settling::Waiting => {}
            }
        }
        // Retain the higher current limit through PS_RDY and SINK_SETTLE on a falling
        // transition.
        let old = self.enforced.get();
        let keep_ma = if target.millivolts < from_mv {
            old.limit_ma.max(target.limit_ma)
        } else {
            target.limit_ma
        };
        let mut io = self.io.lock().await;
        stage::settled(io.port(self.index).await?, keep_ma).await?;
        if target.millivolts == 5000 {
            io.high_voltage(self.index, false).await?;
        }
        if keep_ma > target.limit_ma {
            self.lowering
                .set(Some((Instant::now() + SINK_SETTLE, target)));
        } else {
            self.lowering.set(None);
            self.enforced.set(target);
        }
        Ok(())
    }

    /// A PD hard reset requires vSafe0V and tSrcRecover before returning to vSafe5V.
    async fn power_cycle(&self) -> Result<(), PortError> {
        self.hold(self.supply.get(), None);
        // Discard the old offers and any silence along with the contract.
        self.offering.set(None);
        self.sent_mw.set(None);
        self.quiet.set(Instant::now());
        self.offers.set(Offers::default());
        self.lowering.set(None);
        self.sink.set(SinkDemand::default());
        // The CC attachment survives a PD hard reset.
        self.update(|status| {
            status.state = PortState::Ready;
            status.pd_request = None;
            status.pd_source_pdos = [0; 4];
            status.contract_mv = 0;
            status.contract_ma = 0;
        });
        // The allocator has to see the sink's reset before `cycle` books its new start.
        self.publish();
        self.transitioning(true);
        let result = self.cycle().await;
        self.transitioning(false);
        self.publish();
        result
    }

    async fn cycle(&self) -> Result<(), PortError> {
        let supply = self.supply.get();
        {
            let mut io = self.io.lock().await;
            io.controls.target(self.index, Supply::Off);
            self.pending.set(None);
            if self.stage_on.get() {
                stage::off(io.port(self.index).await?).await?;
                self.stage_on.set(false);
            }
            io.discharge(self.index, true).await?;
        }
        if !self
            .vbus_within(Duration::from_millis(650), power::safe_zero)
            .await
        {
            return Err(PortError::DischargeTimeout);
        }
        Timer::after(RECOVER).await;
        // The old contract stays reserved until here, so peers can't take its power. By now
        // the allocator has granted a share to a sink that hasn't asked for anything yet.
        self.book();
        let start_ma = self.enforced.get().limit_ma;
        self.phy.set_current(start_ma).await?;
        {
            let mut io = self.io.lock().await;
            io.high_voltage(self.index, false).await?;
            io.discharge(self.index, false).await?;
            if supply == Supply::External {
                self.stage_on.set(true);
                stage::five_volts(io.port(self.index).await?, start_ma).await?;
            }
        }
        self.phy.pd_reset().await?;
        if supply == Supply::External {
            Timer::after_millis(20).await;
            let mut io = self.io.lock().await;
            stage::check_status(io.port(self.index).await?).await?;
        }
        if !self.close(&mut *self.io.lock().await) {
            return Err(PortError::Protocol);
        }
        if !self
            .vbus_within(VBUS_ON, |mv| power::safe_five(mv) && self.voltage_valid())
            .await
        {
            return Err(PortError::Voltage);
        }
        Ok(())
    }

    /// Discharge VBUS. Keep the original fault and CC pin for recovery.
    async fn finish(
        &self,
        outcome: Result<End, PortError>,
    ) -> Option<(PortError, Option<Orientation>)> {
        let now = Instant::now();
        // VBUS can also fail to start on an overloaded rail.
        let outcome = match outcome {
            // The trip interrupt only opens the switch with the input up, so input loss can't
            // explain it. It outranks whatever ended the port's task first.
            _ if trip::tripped(self.index) => Err(PortError::Short),
            Err(PortError::Voltage) if self.rail_low() => Ok(End::Unfunded),
            Err(PortError::Voltage) if self.lost_input() => Ok(End::SupplyChanged),
            // A fault can beat the trip interrupt to a short by a reading or two.
            Err(error) if !holds_off(error) && trip::suspect(self.index) => Err(PortError::Short),
            outcome => outcome,
        };
        // The ADC can report a collapse before the allocator sees input loss.
        if self.driving.get()
            && !self.shared.awaiting_input.get()
            && self.shared.power_policy.get().setpoint().is_some()
            && matches!(
                outcome,
                Ok(End::NoSupply | End::SupplyChanged | End::Unfunded | End::Withdrawn)
            )
        {
            self.update(|status| status.enabled = false);
        }
        // The readings around a short are captured when its trip is logged.
        if matches!(outcome, Err(_) | Ok(End::CcOpen(_)))
            && !trip::tripped(self.index)
            && !self.shared.recorder.borrow_mut().capture(now.as_micros())
        {
            log!(Info, port self.index, "VBUS not captured, less than 5s after the last");
        }
        // A requested cycle still has to report a protection or discharge fault.
        let wanted = self.shared.power_cycle.get() == PowerCycle::Idle
            && (self.stopping().is_some()
                || (self.powered.get() && !self.shared.grant.get().admitted()));
        let before = self.shared.snapshot();
        // An ordinary detach returns to Unattached.SRC. During cable discovery the
        // other pin may still be sourcing VCONN, so keep the full release path there.
        let detached = match outcome {
            Ok(End::CcOpen(When::Starting)) => true,
            Ok(End::CcOpen(When::Attached)) => {
                matches!(before.state, PortState::Ready | PortState::Contract)
            }
            _ => false,
        };
        let keep_rp = detached
            && !wanted
            && self.shared.power_cycle.get() == PowerCycle::Idle
            && !shutting_down(&before)
            && self.pins().is_ok();
        let snapshot = |contract: Contract| FaultContract {
            millivolts: contract.millivolts,
            operating_ma: contract.operating_ma,
            limit_ma: contract.limit_ma,
        };
        let sample = FaultSample {
            uptime_ms: now_ms(),
            state: before.state,
            vbus_mv: before.vbus_mv,
            faults: before.faults,
            contract: self.contract.get().map(snapshot),
            target: self.pending.get().map(|(target, _)| snapshot(target)),
        };
        let external = self.supply.get() == Supply::External;
        let mut error = outcome.err();
        if let Some(PortError::PortProtection {
            pins,
            converter_status,
        }) = &mut error
            && pins.power
            && external
            && self.stage_on.get()
        {
            // FB/INT is shared with the host eFuse and STATUS clears on read.
            let mut io = self.io.lock().await;
            if let Ok(bus) = io.port(self.index).await {
                *converter_status = stage::status(bus).await.ok();
            }
        }
        let (ended, fault) = if self.driving.get() {
            ("supply stopped", "supply stopped by a fault")
        } else if before.orientation.is_some() {
            ("attachment ended", "attachment ended by a fault")
        } else {
            (
                "stopped waiting for a device",
                "waiting for a device failed",
            )
        };
        match (outcome, error) {
            (Ok(end), _) => log!(Info, port self.index, "{ended}: {end}"),
            (Err(_), Some(error)) if wanted => {
                log!(Info, port self.index, "{ended}, with an error while stopping: {error}");
            }
            (Err(error), None) | (Err(_), Some(error)) => {
                log!(Error, port self.index, "{fault}: {error}");
            }
        }

        self.hold(self.supply.get(), None);
        self.pending.set(None);
        self.offering.set(None);
        self.sent_mw.set(None);
        self.contract_hold.set(ContractHold::default());
        self.offers.set(Offers::default());
        self.cable.set(Cable::Standard);
        self.lowering.set(None);
        self.sink.set(SinkDemand::default());
        self.fault.set(None);
        self.phy.failure();
        self.shared.action.take();
        self.send_action.reset();
        let transmitting = self.transmitting.take();
        self.update(|status| {
            if status.orientation.take().is_some() {
                status.generation = status.generation.wrapping_add(1);
            }
            status.state = PortState::Discharging;
            status.type_c_ma = 0;
            status.pd_transition = false;
            status.pd_source_pdos = [0; 4];
            status.cable = None;
            status.pd_sink_pdos = [0; 7];
            status.pd_identity = None;
            status.pd_request = None;
            status.debug_actions = DebugActions::Pending;
            status.debug_usb_mapped = None;
            status.contract_mv = 0;
            status.contract_ma = 0;
            if status.enabled
                && self.shared.power_cycle.get() == PowerCycle::Idle
                && status.command_result == CommandResult::Pending
            {
                let result = match transmitting {
                    Some(command) => self.phy.interrupted_action(command.action),
                    None if error.is_some() => CommandResult::Failed(CommandError::Hardware),
                    None => CommandResult::Failed(CommandError::StaleAttachment),
                };
                request::complete(status, status.command_id, result);
            }
        });
        let released = self.release(keep_rp).await;
        if let Err(error) = released {
            let level = if wanted {
                LogLevel::Info
            } else {
                LogLevel::Error
            };
            log::write(level, self.index, format_args!("shutdown failed: {error}"));
        }
        // The trip interrupt can also open the switch while the release waits for the bus.
        let error = if trip::clear(self.index) {
            Some(PortError::Short)
        } else {
            error.or(released.err()).filter(|_| !wanted)
        };
        self.update(|status| {
            status.supply = Supply::Off;
            status.operation = None;
            if error.is_some() && self.shared.power_cycle.take() != PowerCycle::Idle {
                status.command_result = CommandResult::Failed(CommandError::Hardware);
            }
            if let Some(error) = error {
                status.latch_fault(error, sample);
                status.recoveries = status.recoveries.saturating_add(1);
            }
        });
        error.map(|error| (error, before.orientation))
    }

    async fn stop_stage(&self, io: &mut Io) -> Result<(), PortError> {
        if self.stage_on.get() && io.controls.shift & crate::outputs::PORT_STAGES_OFF == 0 {
            stage::off(io.port(self.index).await?).await?;
        }
        self.stage_on.set(false);
        Ok(())
    }

    async fn release(&self, keep_rp: bool) -> Result<(), PortError> {
        let mut io = self.io.lock().await;
        io.controls.target(self.index, Supply::Off);
        let powered = self.powered.replace(false);
        if self.shared.power_cycle.get() == PowerCycle::Opening {
            let mw = self
                .shared
                .snapshot()
                .reserved_mw
                .min(self.shared.grant.get().budget_mw());
            self.shared.power_cycle.set(PowerCycle::Starting {
                mw,
                deadline: now_ms() + request::VACANT_MS,
            });
        }
        self.booked.set(false);
        self.publish();
        // The shared enable holds every converter in reset without external power.
        if io.controls.shift & crate::outputs::PORT_STAGES_OFF != 0 {
            self.stage_on.set(false);
        }
        let mut result = match io.port(self.index).await {
            Ok(bus) => {
                let released = if keep_rp {
                    phy::detach(bus).await
                } else {
                    phy::release(bus).await
                };
                if self.stage_on.get() {
                    let off = stage::off(bus).await;
                    self.stage_on.set(off.is_err());
                    released.and(off)
                } else {
                    released
                }
            }
            Err(error) => Err(error),
        };
        if powered {
            result = result.and(io.discharge(self.index, true).await);
            if keep_rp
                && result.is_err()
                && let Ok(bus) = io.port(self.index).await
            {
                let _ = phy::release(bus).await;
            }
            drop(io);
            let quiet = self
                .vbus_within(Duration::from_secs(1), power::safe_zero)
                .await;
            let mut io = self.io.lock().await;
            result = result
                .and(io.high_voltage(self.index, false).await)
                .and(io.discharge(self.index, false).await);
            if !quiet {
                result = result.and(Err(PortError::DischargeTimeout));
            }
        } else {
            // An attachment can be cancelled while bleeding a backfed
            // connector, before we ever close its output switch.
            result = result.and(io.discharge(self.index, false).await);
            drop(io);
        }
        if keep_rp {
            if result.is_ok() {
                return Ok(());
            }
            if let Ok(bus) = self.io.lock().await.port(self.index).await {
                let _ = phy::release(bus).await;
            }
        }
        // tErrorRecovery with Rp removed.
        Timer::after_millis(30).await;
        result
    }

    async fn recover(
        &self,
        outcome: Result<End, PortError>,
        strikes: &mut Strikes,
        int: &mut Input<'static, Async>,
    ) {
        let input = self.shared.grant.get().input_supply();
        let before = self.shared.snapshot();
        if let Some((error, orientation)) = self.finish(outcome).await {
            // A supply can't tell when its load changes, so only a command retries it.
            let reason = if holds_off(error) || self.driving.get() {
                Hold::Protection
            } else if strikes.strike(now_ms()) {
                Hold::Strikes(input)
            } else {
                return;
            };
            self.hold_off(orientation, reason, int).await;
            strikes.clear();
        } else if matches!(outcome, Ok(End::CcOpen(_)))
            && shutting_down(&before)
            && self.shared.power_policy.get().setpoint().is_none()
            && self.status().enabled
            && self.status().command_id == before.command_id
        {
            self.hold_off(before.orientation, Hold::Shutdown, int).await;
        }
    }

    async fn hold_off(
        &self,
        orientation: Option<Orientation>,
        reason: Hold,
        int: &mut Input<'static, Async>,
    ) {
        match reason {
            Hold::Shutdown => {
                log!(Info, port self.index, "held off until unplug after Mac shutdown");
                self.update(|status| {
                    status.enabled = false;
                    status.state = PortState::Disabled;
                });
            }
            Hold::Protection | Hold::Strikes(_) => {
                let why = match reason {
                    Hold::Strikes(_) => "repeated faults",
                    _ => "a fault that isn't retried",
                };
                log!(Error, port self.index, "held off after {why}");
                self.update(|status| status.state = PortState::Fault);
            }
        }
        let debounce = Duration::from_millis(power::HELD_UNPLUG_MS);
        self.publish();
        self.shared.rearm.set(false);
        // Rp on the sink's CC line shows the unplug without powering VBUS.
        let mut watching = match orientation {
            Some(orientation) => {
                self.phy.init().await.is_ok() && self.phy.attach(orientation).await.is_ok()
            }
            None => false,
        };
        let mut open_since = None;
        while !self.shared.rearm.take() {
            if let Hold::Strikes(held) = reason
                && self.shared.grant.get().input_supply() != held
            {
                break;
            }
            if !watching {
                self.shared.wake.wait().await;
                continue;
            }
            let detached = open_since.map(|since| Instant::from_millis(since) + debounce);
            watching = self.attend(int, detached).await.is_ok();
            let pins = self.shared.pins.get();
            let clear =
                pins.is_some_and(|pins| !pins.cc && !pins.power) && power::safe_zero(self.vbus());
            if power::cc_detached(
                &mut open_since,
                watching && clear && self.phy.cc_open(),
                now_ms(),
                debounce.as_millis(),
            ) {
                if matches!(reason, Hold::Shutdown) && !self.shared.rearm.get() {
                    self.update(|status| status.enabled = true);
                }
                break;
            }
        }
        if let Ok(bus) = self.io.lock().await.port(self.index).await {
            let _ = phy::release(bus).await;
        }
        self.update(|status| {
            status.error = None;
            status.fault_sample = None;
            status.operation = None;
        });
    }
}

/// What a hub asks a device once its contract settles. Nothing depends on the answers.
#[derive(Clone, Copy)]
enum Question {
    Capabilities,
    Identity,
}

impl Question {
    fn event(self) -> Event {
        match self {
            Self::Capabilities => Event::RequestSinkCapabilities,
            Self::Identity => Event::Discover(
                VdmHeaderStructured::default()
                    .with_standard_or_vid(0xff00)
                    .with_command(VdmCommand::DiscoverIdentity),
            ),
        }
    }

    fn next(self) -> Option<Self> {
        match self {
            Self::Capabilities => Some(Self::Identity),
            Self::Identity => None,
        }
    }
}

struct Policy<'a, 'p> {
    port: &'a Port<'p>,
    /// Offers that differ from the advertised ones, and since when.
    candidate: Option<(Offers, Instant)>,
    ask_due: Instant,
    /// The next question, until each has been asked.
    question: Option<Question>,
}

impl DevicePolicyManager for Policy<'_, '_> {
    // A sleeping sink can start listening long after it starts drawing power.
    const CONTINUE_DISCOVERY: bool = true;

    fn source_capabilities(&mut self) -> SourceCapabilities {
        let offers = self.port.offering.get().unwrap_or_else(|| {
            let current = self.port.current_offers();
            if current.is_empty() {
                self.port.offers.get()
            } else {
                current
            }
        });
        self.port.offering.set(Some(offers));
        self.port.publish();
        offers.capabilities()
    }

    async fn evaluate_request(&mut self, request: &PowerSource) -> CapabilityResponse {
        self.port.quiet.set(Instant::now());
        self.port.publish();
        let PowerSource::FixedVariableSupply(request) = request else {
            return CapabilityResponse::Reject;
        };
        if self.port.accept(*request) {
            CapabilityResponse::Accept
        } else {
            let port = self.port;
            port.rejected.set(port.rejected.get().saturating_add(1));
            port.shared.wake.signal(());
            CapabilityResponse::Reject
        }
    }

    async fn transition_power(&mut self, _request: &PowerSource) -> Result<(), ()> {
        let moved = self.port.transition().await;
        self.port.quiet.set(Instant::now());
        moved.map_err(|error| self.port.fail(error))
    }

    async fn hard_reset(&mut self) -> Result<(), ()> {
        let port = self.port;
        log!(Info, port port.index, "cycling VBUS for Hard Reset");
        let cycled = port.power_cycle().await;
        port.quiet.set(Instant::now());
        cycled.map_err(|error| port.fail(error))
    }

    async fn inform(&mut self, info: Info) {
        let port = self.port;
        port.quiet.set(Instant::now());
        match info {
            Info::SprSinkCapabilities(Some(sink)) => port.update(|status| {
                for (slot, pdo) in status.pd_sink_pdos.iter_mut().zip(sink.pdos()) {
                    *slot = pdo.to_raw();
                }
            }),
            Info::Discovery(Some((header, objects)))
                if matches!(header.command_type(), VdmCommandType::ResponderACK) =>
            {
                port.update(|status| status.pd_identity = objects.first_chunk().copied());
            }
            _ => {}
        }
    }

    /// The PD engine runs this future in Ready and cancels it on an incoming message. PD
    /// 2.0 has no collision avoidance. Sending new offers across a sink's request can
    /// trigger a hard reset.
    async fn get_event(&mut self) -> Event {
        let port = self.port;
        // Ready can follow an incoming message that displaced our proposal.
        if port
            .offering
            .get()
            .is_some_and(|pending| pending != port.offers.get())
        {
            port.offering.set(Some(port.offers.get()));
            port.publish();
        }
        loop {
            let offers = port.current_offers();
            if offers == port.offers.get() || offers.is_empty() {
                self.candidate = None;
            } else if port.contract.get().is_none() {
                // A rejected first request leaves the engine waiting for replacement
                // offers.
                self.candidate = None;
                port.offering.set(Some(offers));
                return Event::UpdatedSourceCapabilities;
            } else if self.candidate.is_none_or(|(held, _)| held != offers) {
                self.candidate = Some((offers, Instant::now()));
            }
            let mut next = None;
            if port.contract.get().is_some()
                && let Some((due, exchange)) = self.next_debug_exchange()
            {
                if Instant::now() < due {
                    sooner(&mut next, due);
                } else {
                    if let Err(error) = self.exchange(exchange).await {
                        port.fail(error);
                        return pending().await;
                    }
                    continue;
                }
            }
            let settled = self.candidate.map(|(offers, since)| {
                if offers.cost_mw() < port.offers.get().cost_mw() {
                    return port.quiet.get() + REQUEST_QUIET;
                }
                let stable = if port.offers.get() == iasis_pd::host_offers() {
                    PRESENCE_SETTLE
                } else {
                    OFFER_SETTLE
                };
                (since + stable).max(port.quiet.get() + OFFER_SETTLE)
            });
            if let Some(settled) = settled {
                // Only unsolicited changes to an existing contract can wait.
                let ready = settled.max(port.next_reoffer.get());
                if Instant::now() >= ready {
                    self.candidate = None;
                    port.defer_reoffers();
                    port.offering.set(Some(offers));
                    return Event::UpdatedSourceCapabilities;
                }
                sooner(&mut next, ready);
            }
            if next.is_none()
                && port.contract.get().is_some()
                && port.shared.snapshot().can_switch(now_ms())
                && let Some(question) = self.question
            {
                let due = port.quiet.get() + apple::DEBUG_QUIET;
                if Instant::now() >= due {
                    // Ask once, whether or not the device answers.
                    self.question = question.next();
                    return question.event();
                }
                sooner(&mut next, due);
            }
            select(port.shared.reoffer.wait(), until(next)).await;
        }
    }
}

impl EprDevicePolicyManager for Policy<'_, '_> {}
impl DrpDevicePolicyManager for Policy<'_, '_> {}
impl SourceDpm for Policy<'_, '_> {}
