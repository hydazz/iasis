//! Board voltage sensing and power allocation between the host and external supply.

use core::ops::RangeInclusive;

use iasis_pd::{
    Contract,
    input::{MAX_INPUT_MV, MIN_BUS_MV, supply_window},
    power::{self as pool, Grant, PortDemand, Reservation},
};
use iasis_protocol::{CommandError, Setpoint, Status, Supply};

use crate::short::FLOOR_MV;

/// Nominal ADC conversion with the 47 kΩ load on the 90.9 kΩ / 10 kΩ divider.
pub fn millivolts(raw: u16) -> Option<u16> {
    (raw <= 4095).then(|| (u32::from(raw) * 39_679 / 4095) as u16)
}

pub fn holds(supply: Supply, millivolts: u16, vbus_mv: Option<u16>) -> bool {
    match supply {
        Supply::HostPresence => safe_presence(vbus_mv),
        Supply::External => {
            let (low, high) = iasis_pd::voltage_window(millivolts);
            vbus_mv.is_some_and(|mv| (low..=high).contains(&mv))
        }
        Supply::Off => false,
    }
}

/// Voltage is measured. The converter does not report the output current.
pub fn regulating(millivolts: u16, vbus_mv: Option<u16>) -> bool {
    let margin = millivolts / 20;
    vbus_mv.is_some_and(|mv| (millivolts - margin..=millivolts + margin).contains(&mv))
}

/// Let a supply limit its current down to where the output switch's driver could lose power
/// and chatter.
pub fn supply_holds(millivolts: u16, vbus_mv: Option<u16>) -> bool {
    vbus_mv.is_some_and(|mv| (FLOOR_MV..=millivolts + millivolts / 20).contains(&mv))
}

/// The converter can slew the full range in 6.4 ms at 2.5 mV/µs.
/// Allow 20 ms for the isolated stage or for a live downward step.
pub const SUPPLY_SLEW_MS: u64 = 20;

/// Only the initial rise can defer undervoltage protection. On a falling
/// reference, give the old voltage a bounded time to reach the new window.
pub struct SupplyMonitor {
    rise_until: u64,
    falling: Option<(u16, u64)>,
    outside: crate::rail::OutOfRange,
}

impl SupplyMonitor {
    pub fn new(rise_until_us: u64) -> Self {
        Self {
            rise_until: rise_until_us,
            falling: None,
            outside: Default::default(),
        }
    }

    pub fn step(&mut self, now_us: u64, old_mv: u16, new_mv: u16) {
        if old_mv != new_mv {
            self.falling = (old_mv > new_mv).then_some((old_mv, now_us + SUPPLY_SLEW_MS * 1000));
        }
    }

    pub fn tripped(&mut self, now_us: u64, target_mv: u16, reading: Option<u16>) -> bool {
        if now_us < self.rise_until && reading.is_some_and(|mv| mv < FLOOR_MV) {
            return false;
        }
        self.rise_until = 0;
        let held = supply_holds(target_mv, reading);
        if held {
            self.falling = None;
        }
        let slewing = self
            .falling
            .is_some_and(|(old, until)| now_us < until && supply_holds(old, reading));
        self.outside
            .take(now_us, Supply::External, held || slewing, false)
    }
}

/// A collapsing input can explain undervoltage on a converter-fed port.
pub fn lost_input(
    supply: Supply,
    millivolts: u16,
    vbus_mv: Option<u16>,
    bus_mv: Option<u16>,
) -> bool {
    supply == Supply::External
        && bus_mv.is_some_and(|mv| mv < MIN_BUS_MV)
        && vbus_mv.is_some_and(|mv| mv < iasis_pd::voltage_window(millivolts).0)
}

/// vSafe0V at the connector.
pub fn safe_zero(mv: Option<u16>) -> bool {
    mv.is_some_and(|mv| mv < 800)
}

/// PD 2.0 Table 7-24. Also check the active feed's own operating window.
pub fn safe_five(mv: Option<u16>) -> bool {
    mv.is_some_and(|mv| (4750..=5500).contains(&mv))
}

/// Allow voltage drop through a bus-powered hub on the host path.
pub const PRESENCE_MV: RangeInclusive<u16> = 4400..=5350;

pub fn safe_presence(mv: Option<u16>) -> bool {
    mv.is_some_and(|mv| PRESENCE_MV.contains(&mv))
}

pub fn input_overvoltage(bus_mv: Option<u16>) -> bool {
    let ceiling = *supply_window(MAX_INPUT_MV).end();
    bus_mv.is_some_and(|mv| u32::from(mv) > ceiling)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Inputs(pub u8);

impl core::fmt::Display for Inputs {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:02x}", self.0)
    }
}

impl Inputs {
    pub fn input_power_good(self) -> bool {
        self.0 & 0x40 == 0
    }

    pub fn input_fault(self) -> bool {
        self.0 & 0x20 == 0
    }

    fn input_ready(self) -> bool {
        self.input_power_good() && !self.input_fault()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HostLimit {
    /// U1182 QB/QC, selecting the parallel 68k/22k ILIM resistors.
    pub bits: u8,
    /// Upper trip threshold including component tolerances.
    pub upper_ma: u16,
}

const PRESENCE_TIERS: [HostLimit; 4] = [
    HostLimit {
        bits: 3,
        upper_ma: 1890,
    },
    HostLimit {
        bits: 2,
        upper_ma: 1450,
    },
    HostLimit {
        bits: 1,
        upper_ma: 550,
    },
    HostLimit {
        bits: 0,
        upper_ma: 170,
    },
];

/// The board load model allows 639 mA at 4.5 V for 5 Gen 2 links, screen, LEDs and passive
/// cables.
const BOARD_MA: u32 = 650;

/// AP22653 bounds include 1% resistor tolerance and the manufacturer's current-limit
/// curves.
pub fn host_limit(allowance_ma: u16) -> Option<HostLimit> {
    PRESENCE_TIERS
        .into_iter()
        .find(|tier| u32::from(allowance_ma) >= BOARD_MA + u32::from(tier.upper_ma))
}

/// The unpowered CH224 protector asserts FLT while the protected bus drains.
pub fn input_fault(asserted: bool, bus_mv: Option<u16>) -> bool {
    asserted && bus_mv.is_none_or(|mv| mv >= MIN_BUS_MV)
}

impl HostLimit {
    /// Bus power for the tier through the 5.16 V logic rail and its 92.4% buck.
    fn cost_mw(self) -> u32 {
        (u32::from(self.upper_ma) * 5164).div_ceil(924)
    }
}

pub struct Sources {
    pub isolate_input: bool,
    pub input_mw: u32,
    pub presence: Option<HostLimit>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum InputAttempt {
    #[default]
    Idle,
    Qualifying,
    Qualified,
    Rejected,
}

impl InputAttempt {
    pub fn sources(
        &mut self,
        status: &Status,
        isolated: bool,
        inputs: Option<Inputs>,
        qualified_mw: Option<u32>,
        admission_mw: Option<u32>,
        blocked: bool,
    ) -> Sources {
        let presence_live = status
            .ports
            .iter()
            .any(|p| p.supply == Supply::HostPresence);
        let host = host_limit(status.host_allowance_ma);
        let can_isolate = host.is_some() && !status.side_power_enabled;
        let ready = inputs.is_some_and(Inputs::input_ready);
        let below_window = status.bus_mv.is_some_and(|mv| mv < MIN_BUS_MV);
        let minimum_mw = PRESENCE_TIERS[3].cost_mw();

        // PG and FLT are upstream of the switch. The isolated bus cannot show recovery.
        if inputs.is_some_and(|pins| !pins.input_ready()) {
            *self = Self::Idle;
        } else if qualified_mw.is_none() {
            let lost =
                *self == Self::Qualified && (below_window || (ready && !blocked && presence_live));
            let expired = *self == Self::Qualifying
                && ready
                && !blocked
                && admission_mw.is_none_or(|mw| mw < minimum_mw);
            if lost || expired {
                *self = Self::Rejected;
            }
        }

        let usable = ready && !blocked && !status.input_fault && *self != Self::Rejected;
        let qualified = qualified_mw.filter(|_| usable && !isolated);
        let admission = admission_mw
            .filter(|&mw| usable && (isolated || *self == Self::Qualifying) && mw >= minimum_mw);
        let needs_isolation = if let Some(mw) = qualified {
            presence_live && mw < minimum_mw
        } else if admission.is_some() {
            false
        } else {
            isolated
                || presence_live
                || *self == Self::Rejected
                || (below_window && !ready)
                || status.bus_mv.is_some_and(|mv| mv < 5000)
        };
        let isolate_input = can_isolate && (needs_isolation || status.input_fault);

        if !isolate_input {
            if qualified.is_some() {
                *self = Self::Qualified;
            } else if admission.is_some() {
                *self = Self::Qualifying;
            }
        } else if qualified.is_some() {
            *self = Self::Idle;
        }

        let presence = if blocked {
            None
        } else if isolate_input {
            host
        } else {
            presence_limit(
                status.host_allowance_ma,
                qualified.or(admission).unwrap_or(0),
            )
        };
        Sources {
            isolate_input,
            input_mw: if isolate_input {
                0
            } else {
                qualified.unwrap_or(0)
            },
            presence,
        }
    }
}

fn presence_limit(allowance_ma: u16, input_mw: u32) -> Option<HostLimit> {
    let host = host_limit(allowance_ma)?;
    PRESENCE_TIERS
        .into_iter()
        .find(|tier| tier.upper_ma <= host.upper_ma && tier.cost_mw() <= input_mw)
}

pub struct Allocation {
    pub tier: Option<HostLimit>,
    pub shares: [Grant; 5],
    /// Bus power left for the stages after reserving presence.
    pub stage_mw: u32,
}

impl Allocation {
    /// Preferred path for a new attachment.
    pub fn supply(&self) -> Supply {
        if pool::capacity(self.stage_mw) > 0
            || self
                .shares
                .iter()
                .any(|share| matches!(share, Grant::External { .. }))
        {
            Supply::External
        } else if self.tier.is_some() {
            Supply::HostPresence
        } else {
            Supply::Off
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PortLoad {
    pub supply: Supply,
    /// Moving from the host rail to a converter would interrupt this attachment.
    pub keep_host_feed: bool,
    pub demand: PortDemand,
}

/// Carry the funded share into the next start. With the switch open, this
/// reservation must yield to live contracts if the input budget shrinks.
pub fn cycling(demand: PortDemand, mw: u32) -> PortDemand {
    PortDemand {
        attached: true,
        demand: iasis_pd::power::DemandState::Unknown,
        priority_mw: mw,
        // Until Rd returns, asking for a full share can force peers to renegotiate.
        limit_mw: (!demand.attached).then_some(mw),
        ..demand
    }
}

/// What a supply can draw at its setpoint.
pub fn supplied(setpoint: Setpoint) -> Contract {
    Contract::direct(setpoint.millivolts, setpoint.milliamps)
}

/// The outputs to start, by port, are applied immediately or refused as a whole. Count
/// what peers can draw now, including offers being sent and manual outputs not yet switched
/// on. A decrease on one selected port cannot fund an increase on another until enforced.
pub fn admit_supply(
    outputs: [Option<Setpoint>; 5],
    input_mv: u16,
    stage_mw: u32,
    reserved: [(u32, Reservation); 5],
) -> Result<(), CommandError> {
    if outputs.iter().all(Option::is_none) {
        return Ok(()); // Settings on disabled ports don't arm an output.
    }
    if input_mv == 0 || stage_mw == 0 {
        return Err(CommandError::NeedsExternalPower);
    }
    let mut total = 0;
    let mut reclaimable = 0;
    for (output, (held, reservation)) in outputs.into_iter().zip(reserved) {
        if let Some(output) = output.map(supplied) {
            if !output.funded(u32::MAX, input_mv) {
                return Err(CommandError::VoltageUnavailable);
            }
            total += held.max(output.cost_mw());
        } else {
            total += held;
            if reservation == Reservation::Offers {
                reclaimable += held.saturating_sub(Contract::USB_DEFAULT.cost_mw());
            }
        }
    }
    if total <= stage_mw {
        Ok(())
    } else if total - reclaimable <= stage_mw {
        Err(CommandError::ReallocatingPower)
    } else {
        Err(CommandError::InsufficientPower)
    }
}

pub fn allocate(
    input_mw: u32,
    input_mv: u16,
    presence: Option<HostLimit>,
    programmed: Option<HostLimit>,
    loads: [PortLoad; 5],
) -> Allocation {
    let mut retaining_host = false;
    let stages = loads.map(|load| {
        let mut demand = load.demand;
        if load.supply == Supply::HostPresence
            && demand.reservation.supply_mw().is_none()
            && (load.keep_host_feed || demand.reservation.continuous())
        {
            demand.attached = false;
            retaining_host = true;
        }
        demand
    });
    let on_presence = loads.iter().any(|load| load.supply == Supply::HostPresence);
    let retained = presence
        .zip(programmed)
        .filter(|_| on_presence)
        .map(|(max, old)| {
            if old.upper_ma <= max.upper_ma {
                old
            } else {
                max
            }
        });
    // A retained host feed can be using a higher tier than it needs. Only
    // squeeze that shared rail to preserve continuous work on the converters,
    // and never at the expense of continuous work on the rail itself.
    let mut tier = retained;
    if let Some(old) = retained
        && !loads.iter().any(|load| {
            load.supply == Supply::HostPresence
                && load.demand.reservation == Reservation::Continuous
        })
    {
        let continuous = pool::continuous_mw(input_mw, &stages);
        if continuous > 0 && continuous + old.cost_mw() > input_mw {
            tier = PRESENCE_TIERS.into_iter().find(|tier| {
                tier.upper_ma <= old.upper_ma && tier.cost_mw() <= input_mw - continuous
            });
        }
    }
    let mut stage_mw = input_mw.saturating_sub(tier.map_or(0, HostLimit::cost_mw));
    let mut shares = pool::allocate(stage_mw, input_mv, stages);
    // Keep the live rail funded while ports can move to their converters at this tier.
    if tier.is_some()
        && !retaining_host
        && !loads.iter().zip(shares).any(|(load, share)| {
            load.supply == Supply::HostPresence && matches!(share, Grant::External { .. })
        })
    {
        tier = None;
        stage_mw = input_mw;
        shares = pool::allocate(stage_mw, input_mv, stages);
    }
    if pool::capacity(input_mw) == 0 && !shares.iter().any(|g| matches!(g, Grant::External { .. }))
    {
        // Leave the rail ready to detect a USB attachment. Until one
        // claims it, the whole input can still fund a small direct output.
        if !on_presence && !stages.iter().any(|port| port.attached) {
            return Allocation {
                tier: presence,
                shares,
                stage_mw,
            };
        }
        tier = presence;
    } else if let Some(ceiling) = presence {
        let overflow = (0..5).any(|i| {
            stages[i].attached && loads[i].supply == Supply::Off && shares[i] == Grant::Off
        });
        if on_presence || overflow {
            let mut spare = input_mw;
            for ((port, grant), load) in stages.iter().zip(shares).zip(loads) {
                let floor = if grant == Grant::Off
                    || (grant.waiting() && load.supply == Supply::HostPresence)
                {
                    0
                } else {
                    port.reservation
                        .supply_mw()
                        .unwrap_or_else(|| Contract::USB_DEFAULT.cost_mw())
                };
                spare = spare.saturating_sub(port.held_mw().max(floor));
            }
            let spare_tier = PRESENCE_TIERS
                .into_iter()
                .find(|tier| tier.upper_ma <= ceiling.upper_ma && tier.cost_mw() <= spare);
            tier = tier
                .into_iter()
                .chain(spare_tier)
                .max_by_key(|limit| limit.upper_ma);
        }
    }
    let remaining = input_mw.saturating_sub(tier.map_or(0, HostLimit::cost_mw));
    if stage_mw != remaining {
        stage_mw = remaining;
        shares = pool::allocate(stage_mw, input_mv, stages);
    }
    for i in 0..5 {
        if tier.is_some()
            && loads[i].demand.attached
            && loads[i].demand.reservation.supply_mw().is_none()
            && (shares[i] == Grant::Off
                || (loads[i].supply == Supply::HostPresence && shares[i].waiting()))
            && loads[i].supply != Supply::External
        {
            shares[i] = Grant::Presence;
        }
    }
    Allocation {
        tier,
        shares,
        stage_mw,
    }
}

/// Budget for the higher of the 2 tiers until the latch write completes.
pub fn while_latching(programmed: Option<HostLimit>, wanted: HostLimit) -> HostLimit {
    programmed
        .filter(|old| old.upper_ma >= wanted.upper_ma)
        .unwrap_or(wanted)
}

pub fn allows(allowance_ma: u16, tier: HostLimit) -> bool {
    host_limit(allowance_ma).is_some_and(|allowed| tier.upper_ma <= allowed.upper_ma)
}

/// A Mac that is shutting down, or whose port has just lost VBUS, can open CC for over
/// 400 ms while still plugged in. A held port waits this long before it counts as unplugged.
pub const HELD_UNPLUG_MS: u64 = 1_000;

pub fn cc_detached(
    open_since: &mut Option<u64>,
    open: bool,
    now_ms: u64,
    debounce_ms: u64,
) -> bool {
    if open {
        now_ms - *open_since.get_or_insert(now_ms) >= debounce_ms
    } else {
        *open_since = None;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_supply_may_limit_its_current_but_not_drop_out_or_overshoot() {
        for (mv, regulates, holds) in [
            (3400, false, false),
            (3500, false, true),
            (11_390, false, true),
            (11_400, true, true),
            (12_600, true, true),
            (12_610, false, false),
        ] {
            assert_eq!(regulating(12_000, Some(mv)), regulates, "{mv}");
            assert_eq!(supply_holds(12_000, Some(mv)), holds, "{mv}");
        }
        assert!(!supply_holds(12_000, None));
    }

    #[test]
    fn editing_a_supply_cannot_suspend_voltage_protection() {
        for next in [12_000, 11_800] {
            let mut monitor = SupplyMonitor::new(275_000);
            assert!(!monitor.tripped(1_000, 12_000, Some(0)));
            assert!(!monitor.tripped(2_000, 12_000, Some(12_000)));
            let mut mv = 12_000;
            for ms in 3..=23 {
                let change = if ms % 2 == 0 { next } else { 12_000 };
                monitor.step(ms * 1000, mv, change);
                mv = change;
                assert_eq!(monitor.tripped(ms * 1000, mv, Some(3300)), ms == 23);
            }
        }
        for reading in [None, Some(21_100)] {
            let mut monitor = SupplyMonitor::new(275_000);
            assert!(!monitor.tripped(0, 20_000, reading));
            monitor.step(10_000, 20_000, 4200);
            assert!(monitor.tripped(20_000, 4200, reading));
        }
    }

    #[test]
    fn a_fall_can_cross_the_window_but_cannot_stick_at_the_old_voltage() {
        let mut monitor = SupplyMonitor::new(0);
        monitor.step(0, 20_000, 4200);
        assert!(!monitor.tripped(0, 4200, Some(20_000)));
        assert!(!monitor.tripped(5_000, 4200, Some(12_000)));
        assert!(!monitor.tripped(10_000, 4200, Some(4200)));
        // Having reached the new setpoint, a rebound no longer counts as a slew.
        assert!(!monitor.tripped(11_000, 4200, Some(10_000)));
        assert!(monitor.tripped(31_000, 4200, Some(10_000)));
        let mut monitor = SupplyMonitor::new(0);
        monitor.step(0, 20_000, 5000);
        assert!(!monitor.tripped(20_000, 5000, Some(20_000)));
        monitor.step(30_000, 5000, 5000);
        assert!(monitor.tripped(40_000, 5000, Some(20_000)));
    }

    #[test]
    fn manual_admission_checks_the_whole_change_and_all_existing_reservations() {
        let output = Setpoint {
            millivolts: 12_000,
            milliamps: 1000,
        };
        let cost = supplied(output).cost_mw();
        let admit = |mask: u8, mv, mw, held: [u32; 5]| {
            admit_supply(
                core::array::from_fn(|i| (mask & (1 << i) != 0).then_some(output)),
                mv,
                mw,
                held.map(|mw| (mw, Reservation::Continuous)),
            )
        };
        assert_eq!(admit(0, 0, 0, [0; 5]), Ok(()));
        assert_eq!(
            admit(1, 0, 0, [0; 5]),
            Err(CommandError::NeedsExternalPower)
        );
        assert_eq!(
            admit(1, 8730, 22_253, [0; 5]),
            Err(CommandError::VoltageUnavailable)
        );
        let held = [5000, 0, 12_345, 0, 0];
        assert_eq!(admit(3, 14_550, 2 * cost + 12_345, held), Ok(()));
        assert_eq!(
            admit(3, 19_400, 2 * cost + 12_344, held),
            Err(CommandError::InsufficientPower)
        );
        let falling = [cost + 1, 0, 0, 0, 0];
        assert_eq!(
            admit(3, 19_400, 2 * cost, falling),
            Err(CommandError::InsufficientPower)
        );
        // Each port is costed at its own setting.
        let small = Setpoint {
            millivolts: 5000,
            milliamps: 500,
        };
        let both = [Some(output), Some(small), None, None, None];
        let total = cost + supplied(small).cost_mw();
        let held = [(0, Reservation::Continuous); 5];
        assert_eq!(admit_supply(both, 19_400, total, held), Ok(()));
        assert_eq!(
            admit_supply(both, 19_400, total - 1, held),
            Err(CommandError::InsufficientPower)
        );
        assert_eq!(
            admit_supply(both, 8730, total, held),
            Err(CommandError::VoltageUnavailable)
        );
    }

    #[test]
    fn reoffer_power_for_a_supply_without_spending_a_live_contract() {
        let input = 19_400;
        let setting = Setpoint {
            millivolts: 4200,
            milliamps: 1000,
        };
        let cost = supplied(setting).cost_mw();
        let peer = Contract::usb(15_000, 1750);
        let pool = peer.cost_mw();
        let mut loads = [PortLoad::default(); 5];
        loads[0].supply = Supply::External;
        loads[0].demand = PortDemand {
            attached: true,
            active: Some(peer),
            advertised_mw: pool,
            demand: pool::DemandState::AtLimit,
            ..Default::default()
        };
        loads[4].demand.requested_mw = cost;
        let admit = |loads: [PortLoad; 5]| {
            admit_supply(
                [None, None, None, None, Some(setting)],
                input,
                pool,
                loads.map(|p| (p.demand.held_mw(), p.demand.reservation)),
            )
        };
        let plan = allocate(pool, input, None, None, loads);
        assert_eq!(plan.shares[4], Grant::Off);
        let Grant::External { mw, .. } = plan.shares[0] else {
            panic!()
        };
        assert_eq!(mw, pool - cost);
        loads[0].demand.advertised_mw = mw;
        assert_eq!(admit(loads), Err(CommandError::ReallocatingPower));
        loads[0].demand.active = Some(Contract::usb(15_000, 1000));
        loads[0].demand.offering_mw = pool;
        assert_eq!(admit(loads), Err(CommandError::ReallocatingPower));
        loads[0].demand.offering_mw = 0;
        assert_eq!(admit(loads), Ok(()));

        // No follow-up request means the old output stays in place.
        loads[4].demand.requested_mw = 0;
        let restored = allocate(pool, input, None, None, loads);
        assert_eq!(restored.shares[4], Grant::Off);
        assert!(matches!(restored.shares[0], Grant::External { mw, .. } if mw == pool));
    }

    #[test]
    fn five_low_current_supplies_dont_reserve_five_usb_starting_allowances() {
        let cost = supplied(Setpoint {
            millivolts: 5000,
            milliamps: 100,
        })
        .cost_mw();
        let mut load = PortLoad::default();
        load.demand.attached = true;
        load.demand.reservation = Reservation::Supply(cost);
        let allocation = allocate(5 * cost, 8730, host_limit(3000), None, [load; 5]);
        assert_eq!(allocation.supply(), Supply::External);
        for share in allocation.shares {
            assert!(matches!(share, Grant::External { mw, .. } if mw == cost));
        }
        let lost = allocate(0, 0, host_limit(3000), None, [load; 5]);
        assert_eq!(lost.shares, [Grant::Off; 5]);
    }

    #[test]
    fn an_idle_rail_allows_a_direct_output_below_the_usb_starting_floor() {
        let budget = pool::power_budget_mw(8730, 15, false);
        let presence = presence_limit(3000, budget);
        let mut loads = [PortLoad::default(); 5];
        let setting = Setpoint {
            millivolts: 5000,
            milliamps: 500,
        };
        let cost = supplied(setting).cost_mw();
        let idle = allocate(budget, 8730, presence, None, loads);
        assert_eq!(idle.supply(), Supply::HostPresence);
        assert_eq!(
            admit_supply(
                [Some(setting), None, None, None, None],
                8730,
                idle.stage_mw,
                [(0, Reservation::Offers); 5]
            ),
            Ok(())
        );
        loads[0].demand.attached = true;
        let usb = allocate(budget, 8730, presence, idle.tier, loads);
        assert_eq!(usb.shares[0], Grant::Presence);
        assert!(usb.stage_mw < cost);
        loads[0].demand = loads[0].demand.into_supply(true, cost);
        let direct = allocate(budget, 8730, presence, idle.tier, loads);
        assert_eq!(direct.tier, None);
        assert!(matches!(direct.shares[0], Grant::External { mw, .. } if mw == cost));
    }

    #[test]
    fn shrink_a_retained_host_tier_before_withdrawing_a_continuous_output() {
        let high = host_limit(3000);
        let mut loads = [PortLoad::default(); 5];
        let large = Contract::usb(5000, 3000);
        loads[0].supply = Supply::HostPresence;
        loads[0].keep_host_feed = true;
        loads[0].demand.attached = true;
        loads[1].supply = Supply::External;
        loads[1].demand.attached = true;
        let direct = Contract::direct(5000, 3000);
        for (load, reservation) in [
            (large, Reservation::Continuous),
            (direct, Reservation::Supply(direct.cost_mw())),
        ] {
            loads[1].demand.active = Some(load);
            loads[1].demand.reservation = reservation;
            let plan = allocate(20_000, 19_400, high, high, loads);
            assert_eq!(plan.tier.unwrap().upper_ma, 550);
            assert_eq!(plan.shares[0], Grant::Presence);
            assert!(matches!(plan.shares[1], Grant::External { mw, .. } if mw >= load.cost_mw()));
            assert_eq!(allocate(50_000, 19_400, high, high, loads).tier, high);
        }
        loads[0].demand.reservation = Reservation::Continuous;
        assert_eq!(allocate(20_000, 19_400, high, high, loads).tier, high);
    }

    #[test]
    fn keep_the_affordable_restore_when_both_protected_outputs_cannot_fit() {
        let high = host_limit(3000);
        let mut loads = [PortLoad::default(); 5];
        loads[0].supply = Supply::HostPresence;
        loads[0].keep_host_feed = true;
        loads[0].demand.attached = true;
        let usb = Contract::usb(5000, 3000);
        let direct = Contract::direct(20_000, 1000);
        loads[1].supply = Supply::External;
        loads[1].demand = PortDemand {
            attached: true,
            active: Some(usb),
            reservation: Reservation::Continuous,
            ..Default::default()
        };
        loads[2].supply = Supply::External;
        loads[2].demand.active = Some(direct);
        loads[2].demand = loads[2].demand.into_supply(true, direct.cost_mw());
        let budget = pool::power_budget_mw(19_400, 30, false);
        let plan = allocate(budget, 19_400, high, high, loads);
        assert_eq!(plan.tier.unwrap().upper_ma, 1450);
        assert_eq!(plan.shares[0], Grant::Presence);
        assert!(matches!(plan.shares[1], Grant::External { mw, .. } if mw >= usb.cost_mw()));
        assert_eq!(plan.shares[2], Grant::Off);
    }

    #[test]
    fn a_fault_requires_continuous_cc_disconnect_before_rearming() {
        let mut since = None;
        for (now, open, detached) in [
            (0, false, false),
            (1000, false, false),
            (1010, true, false),
            (1159, true, false),
            (1160, false, false),
            (1200, true, false),
            (1349, true, false),
            (1350, true, true),
        ] {
            assert_eq!(cc_detached(&mut since, open, now, 150), detached);
        }
    }

    #[test]
    fn shutdown_ignores_the_mac_reset_and_rearms_after_unplug() {
        let mut since = None;
        for (now, open, detached) in [
            (0, true, false),
            (420, true, false),
            (421, false, false),
            (310_000, false, false),
            (311_000, true, false),
            (311_999, true, false),
            (312_000, true, true),
        ] {
            assert_eq!(cc_detached(&mut since, open, now, HELD_UNPLUG_MS), detached);
        }
    }

    #[test]
    fn readings_fail_closed() {
        assert_eq!(millivolts(4096), None);
        assert!(safe_zero(Some(750)));
        assert!(!safe_zero(Some(850)));
        assert!(!safe_zero(None));
        assert!(holds(Supply::External, 9000, Some(9000)));
        assert!(!holds(Supply::External, 9000, Some(5100)));
        assert!(!holds(Supply::External, 9000, None));
        assert!(holds(Supply::HostPresence, 0, Some(4500)));
        assert!(!holds(Supply::Off, 5000, Some(5000)));
        assert!(safe_presence(Some(4500)));
        assert!(!safe_five(Some(4500)));
        assert!(!safe_five(Some(4749)));
        assert!(safe_five(Some(4750)));
        assert!(safe_five(Some(5500)));
        assert!(!safe_five(Some(5501)));
        assert!(!safe_five(None));
        assert!(!safe_presence(Some(4300)));
        assert!(!safe_presence(None));
    }

    #[test]
    fn the_input_ceiling_allows_spr_tolerance_but_excludes_epr() {
        for mv in [9000, 15_000, 20_000, 21_500] {
            assert!(!input_overvoltage(Some(mv)));
        }
        for mv in [21_600, 28_000, 29_400] {
            assert!(input_overvoltage(Some(mv)));
        }
        assert!(!input_overvoltage(None));
    }

    #[test]
    fn host_tiers_never_spend_the_board_reservation() {
        assert_eq!(host_limit(1500).unwrap().bits, 1);
        assert_eq!(host_limit(3000).unwrap().bits, 3);
        for allowance in 0..=3000 {
            if let Some(tier) = host_limit(allowance) {
                assert!(u32::from(tier.upper_ma) + BOARD_MA <= u32::from(allowance));
            }
        }
    }

    #[test]
    fn a_cycle_retains_a_funded_start_without_spending_it_twice() {
        let pool = pool::power_budget_mw(19_400, 94, false);
        let mut loads = [PortLoad::default(); 5];
        for load in &mut loads {
            load.demand.attached = true;
        }
        let held = iasis_pd::offer_budget_mw(19_400, 30);
        loads[4].demand = cycling(loads[4].demand, held);
        let allocation = allocate(pool, 19_400, None, None, loads);
        assert_eq!(loads[4].demand.held_mw(), 0);
        assert!(
            matches!(allocation.shares[4], Grant::External { start, .. } if start.limit_ma == 3000)
        );
        let mut total = held;
        for share in &allocation.shares[..4] {
            let Grant::External { mw, .. } = share else {
                panic!()
            };
            total += mw;
        }
        assert!(total <= pool);
        // Booking 5 V must cover the live start without returning the rest of
        // the allocation to the other ports before the initial PD offer.
        loads[4].demand.active = Some(Contract::USB_DEFAULT);
        loads[4].demand = cycling(loads[4].demand, held);
        assert_eq!(loads[4].demand.held_mw(), Contract::USB_DEFAULT.cost_mw());
        let booked = allocate(pool, 19_400, None, None, loads);
        assert!(matches!(booked.shares[4], Grant::External {mw, ..} if mw == held));
    }

    #[test]
    fn an_open_cycle_preserves_peer_offers() {
        let mut loads = [PortLoad::default(); 5];
        let held = Contract::TYPE_C[1].cost_mw();
        let peer = iasis_pd::offer_budget_mw(19_400, 45);
        loads[0].demand = cycling(PortDemand::default(), held);
        loads[1].demand = PortDemand {
            attached: true,
            advertised_mw: peer,
            ..Default::default()
        };
        let allocation = allocate(held + peer, 19_400, None, None, loads);
        assert!(matches!(allocation.shares[1], Grant::External { mw, .. } if mw == peer));
        loads[0].demand = cycling(
            PortDemand {
                attached: true,
                ..Default::default()
            },
            held,
        );
        let connected = allocate(held + peer, 19_400, None, None, loads);
        assert!(
            matches!(connected.shares[1], Grant::External { mw, .. } if mw == (held + peer) / 2)
        );
    }

    #[test]
    fn an_open_cycle_yields_to_a_live_contract_on_a_smaller_supply() {
        let mut loads = [PortLoad::default(); 5];
        loads[0].demand = cycling(loads[0].demand, Contract::TYPE_C[0].cost_mw());
        let active = Contract::usb(20_000, 1000);
        loads[1].demand = PortDemand {
            attached: true,
            active: Some(active),
            ..Default::default()
        };
        let reduced = allocate(active.cost_mw() + 1000, 19_400, None, None, loads);
        assert!(matches!(reduced.shares[1], Grant::External {mw, ..} if mw >= active.cost_mw()));
        assert_eq!(reduced.shares[0], Grant::Off);
    }

    #[test]
    fn a_tier_change_enforces_the_larger_while_it_latches() {
        let [high, low] = [host_limit(3000).unwrap(), host_limit(1500).unwrap()];
        assert_eq!(while_latching(None, low), low);
        assert_eq!(while_latching(Some(high), low), high);
        assert_eq!(while_latching(Some(low), high), high);
        assert!(allows(3000, low) && allows(3000, high));
        assert!(allows(1500, low) && !allows(1500, high));
        assert!(!allows(0, low));
    }

    #[test]
    fn retaining_a_feed_cannot_override_the_host_allowance() {
        let loads = [PortLoad {
            supply: Supply::HostPresence,
            keep_host_feed: true,
            demand: PortDemand {
                attached: true,
                ..Default::default()
            },
        }; 5];
        let high = host_limit(3000);
        let reduced = allocate(0, 0, host_limit(1500), high, loads);
        assert_eq!(reduced.tier.unwrap().upper_ma, 550);
        assert_eq!(reduced.shares, [Grant::Presence; 5]);

        let lost = allocate(0, 0, None, reduced.tier, loads);
        assert_eq!(lost.tier, None);
        assert_eq!(lost.shares, [Grant::Off; 5]);
    }

    #[test]
    fn only_the_held_port_stays_on_presence_when_the_supply_arrives() {
        let sink = PortDemand {
            attached: true,
            ..Default::default()
        };
        let mut loads = [PortLoad {
            demand: sink,
            ..Default::default()
        }; 5];
        let tier = host_limit(3000);
        let host = allocate(0, 0, tier, None, loads);
        assert_eq!(host.shares, [Grant::Presence; 5]);

        for load in &mut loads {
            load.supply = Supply::HostPresence;
        }
        loads[0].keep_host_feed = true;
        let plan = allocate(60_000, 19_000, tier, tier, loads);
        assert_eq!(plan.supply(), Supply::External);
        assert_eq!(plan.shares[0], Grant::Presence);
        assert_eq!(plan.tier, tier);
        assert_eq!(plan.stage_mw, 60_000 - tier.unwrap().cost_mw());
        assert!(
            plan.shares[1..]
                .iter()
                .all(|grant| matches!(grant, Grant::External { .. }))
        );
        for load in &mut loads[1..] {
            load.supply = Supply::External;
        }
        loads[1].demand.reservation = Reservation::Continuous;
        let lost = allocate(0, 0, tier, tier, loads);
        assert_eq!(lost.shares[0], Grant::Presence);
        assert_eq!(lost.shares[1..], [Grant::Off; 4]);

        loads[0].keep_host_feed = false;
        let finished = allocate(60_000, 19_000, tier, tier, loads);
        assert!(matches!(finished.shares[0], Grant::External { .. }));
    }

    #[test]
    fn a_protected_contract_keeps_presence_while_the_isolated_supply_qualifies_and_falls() {
        let mut status = Status {
            host_allowance_ma: 3000,
            ..Status::default()
        };
        status.ports[0].supply = Supply::HostPresence;
        let mut loads = [PortLoad::default(); 5];
        loads[0].supply = Supply::HostPresence;
        loads[0].demand.attached = true;
        loads[0].demand.reservation = Reservation::Continuous;
        let mut isolated = true;
        let mut programmed = host_limit(3000);
        let mut attempt = InputAttempt::default();
        for (bus_mv, fault, admission, qualified, expected_gate, expected_ma) in [
            (800, false, None, None, true, 1890),        // host only
            (800, false, Some(0), None, true, 1890),     // weak or unknown input
            (800, false, Some(4500), None, false, 550),  // input admitted at a funded tier
            (8300, false, Some(4500), None, false, 550), // bus ramp
            (20_180, false, None, Some(19_400), false, 1890),
            (9000, false, None, Some(600), true, 1890), // the supply can no longer fund presence
            (5920, false, None, None, true, 1890),      // bus on removal
            (980, false, None, None, true, 1890),
        ] {
            status.bus_mv = Some(bus_mv);
            status.input_fault = fault;
            let inputs = if qualified.is_some() || admission.is_some_and(|mw| mw > 0) {
                Inputs(0xb0)
            } else {
                Inputs(0xd0)
            };
            let src = attempt.sources(&status, isolated, Some(inputs), qualified, admission, false);
            assert_eq!(src.isolate_input, expected_gate);
            let plan = allocate(src.input_mw, 19_000, src.presence, programmed, loads);
            assert_eq!(plan.shares[0], Grant::Presence);
            assert_eq!(plan.tier.unwrap().upper_ma, expected_ma);
            if qualified.is_none() {
                assert_eq!(plan.stage_mw, 0);
            }
            isolated = src.isolate_input;
            programmed = plan.tier;
        }
        status.host_allowance_ma = 0;
        let src = attempt.sources(&status, true, Some(Inputs(0xd0)), None, None, false);
        assert!(src.presence.is_none() && !src.isolate_input);
    }

    #[test]
    fn falling_bus_rejects_stale_admission_until_the_input_recovers() {
        let mut status = Status {
            host_allowance_ma: 1500,
            ..Status::default()
        };
        let mut attempt = InputAttempt::default();
        let mut isolated = false;
        for (mv, pins, qualified, expected_gate, expected_state) in [
            (20_170, 0xb0, Some(86_450), false, InputAttempt::Qualified),
            (16_700, 0xb0, None, false, InputAttempt::Qualified),
            (5930, 0xb0, None, true, InputAttempt::Rejected),
            (1620, 0xb0, None, true, InputAttempt::Rejected),
            (1620, 0xd0, None, true, InputAttempt::Idle),
            (1620, 0xb0, None, false, InputAttempt::Qualifying),
            (6400, 0xb0, None, false, InputAttempt::Qualifying),
            (20_170, 0xb0, Some(25_560), false, InputAttempt::Qualified),
        ] {
            status.bus_mv = Some(mv);
            let src = attempt.sources(
                &status,
                isolated,
                Some(Inputs(pins)),
                qualified,
                Some(5500),
                false,
            );
            assert_eq!(attempt, expected_state);
            assert_eq!(src.isolate_input, expected_gate);
            assert_eq!(src.input_mw, qualified.unwrap_or(0));
            assert_eq!(
                src.presence,
                (mv != 16_700).then(|| host_limit(1500).unwrap())
            );
            isolated = src.isolate_input;
        }
    }

    #[test]
    fn loss_during_a_feed_switch_does_not_reopen_the_input_on_old_admission() {
        let mut status = Status {
            host_allowance_ma: 1500,
            bus_mv: Some(16_850),
            ..Status::default()
        };
        status.ports[0].supply = Supply::HostPresence;
        let mut attempt = InputAttempt::Qualified;
        let ready = Some(Inputs(0xb0));
        let lost = attempt.sources(&status, false, ready, None, None, false);
        assert!(lost.isolate_input);
        assert_eq!(lost.presence, host_limit(1500));
        let stale = attempt.sources(&status, true, ready, None, Some(22_253), false);
        assert!(stale.isolate_input);
        assert_eq!(stale.presence, host_limit(1500));
    }

    #[test]
    fn a_failed_input_keeps_its_rejection_until_upstream_signals_change() {
        let mut status = Status {
            host_allowance_ma: 1500,
            bus_mv: Some(6000),
            ..Status::default()
        };
        let mut attempt = InputAttempt::Qualifying;
        let ready = Some(Inputs(0xb0));
        let unreadable = attempt.sources(&status, false, None, None, None, true);
        assert!(unreadable.isolate_input && unreadable.presence.is_none());
        assert_eq!(attempt, InputAttempt::Qualifying);

        let failed = attempt.sources(&status, true, ready, None, None, false);
        assert!(failed.isolate_input);
        assert_eq!(attempt, InputAttempt::Rejected);

        for (allowance, side_power, inputs, isolate) in [
            (0, false, ready, false),
            (1500, true, ready, false),
            (1500, false, None, true),
            (1500, false, ready, true),
        ] {
            status.host_allowance_ma = allowance;
            status.side_power_enabled = side_power;
            let stale = attempt.sources(&status, false, inputs, None, Some(5500), false);
            assert_eq!(attempt, InputAttempt::Rejected);
            assert_eq!(stale.isolate_input, isolate);
            assert_eq!(
                stale.presence,
                if isolate { host_limit(1500) } else { None }
            );
            assert_eq!(stale.input_mw, 0);
        }

        let removed = attempt.sources(&status, true, Some(Inputs(0xd0)), None, None, false);
        assert!(removed.isolate_input);
        assert_eq!(attempt, InputAttempt::Idle);
        let inserted = attempt.sources(&status, true, ready, None, Some(5500), false);
        assert!(!inserted.isolate_input && inserted.input_mw == 0);
        assert_eq!(attempt, InputAttempt::Qualifying);
        status.bus_mv = Some(20_000);
        let qualified = attempt.sources(&status, false, ready, Some(25_568), None, false);
        assert!(!qualified.isolate_input && qualified.input_mw == 25_568);
    }

    #[test]
    fn the_input_remains_connected_for_external_boot_and_a_retained_side_feed() {
        let mut status = Status {
            bus_mv: Some(8900),
            ..Status::default()
        };
        let mut attempt = InputAttempt::default();
        let ready = Some(Inputs(0xb0));
        assert!(
            !attempt
                .sources(&status, false, ready, None, None, false)
                .isolate_input
        );
        let qualified = attempt.sources(&status, false, ready, Some(15_000), None, false);
        assert_eq!(qualified.input_mw, 15_000);
        assert!(qualified.presence.is_none());
        let unplugged = attempt.sources(&status, false, None, None, None, false);
        assert_eq!(unplugged.input_mw, 0);
        assert!(unplugged.presence.is_none());
        status.side_power_enabled = true;
        status.host_allowance_ma = 3000;
        status.input_fault = true;
        let tripped = attempt.sources(&status, false, Some(Inputs(0x90)), None, Some(8000), false);
        assert!(!tripped.isolate_input && tripped.presence.is_none() && tripped.input_mw == 0);
        let blocked = attempt.sources(&Status::default(), false, ready, Some(15_000), None, true);
        assert_eq!(blocked.input_mw, 0);
        assert!(blocked.presence.is_none());
    }

    #[test]
    fn a_stage_waits_for_a_peer_to_release_watts_before_considering_presence() {
        let start = Contract::USB_DEFAULT.cost_mw();
        let mut loads = [PortLoad::default(); 5];
        loads[0].supply = Supply::External;
        loads[0].demand = PortDemand {
            attached: true,
            active: Some(Contract::USB_DEFAULT),
            advertised_mw: 3 * start,
            ..Default::default()
        };
        loads[1].demand.attached = true;
        let tier = host_limit(3000);
        let waiting = allocate(3 * start, 19_000, tier, None, loads);
        assert_eq!(waiting.shares[1], Grant::Waiting);
        assert!(waiting.tier.is_none());
        loads[0].demand.advertised_mw = start;
        let started = allocate(3 * start, 19_000, tier, None, loads);
        assert!(matches!(started.shares[1], Grant::External { .. }));
        // The supply covers 1 externally powered port and the lowest shared tier.
        let weak = start + 1000;
        let first = allocate(weak, 19_000, tier, None, loads);
        assert_eq!(first.tier.unwrap().upper_ma, 170);
        assert_eq!(first.shares[1], Grant::Presence);
        loads[1].supply = Supply::HostPresence;
        let held = allocate(weak, 19_000, tier, first.tier, loads);
        assert_eq!(held.shares, first.shares);
        assert_eq!(held.tier, first.tier);

        loads[0].demand.advertised_mw = 2 * start;
        let budget = 2 * start + 1000;
        let waiting = allocate(budget, 19_000, tier, held.tier, loads);
        assert_eq!(waiting.shares[1], Grant::Presence);
        loads[0].demand.advertised_mw = start;
        let ready = allocate(budget, 19_000, tier, waiting.tier, loads);
        assert!(matches!(ready.shares[1], Grant::External { .. }));
    }

    #[test]
    fn an_idle_port_can_charge_from_a_supply_too_small_for_its_previous_limiter_tier() {
        let mut loads = [PortLoad::default(); 5];
        loads[0].demand.attached = true;
        loads[0].supply = Supply::HostPresence;
        let input_mw = Contract::USB_DEFAULT.cost_mw() + 1000;
        let allowed = presence_limit(3000, input_mw);
        let plan = allocate(input_mw, 9000, allowed, host_limit(3000), loads);
        assert!(matches!(plan.shares[0], Grant::External { .. }));
        assert!(plan.stage_mw + plan.tier.map_or(0, HostLimit::cost_mw) <= input_mw);
    }

    #[test]
    fn a_weak_supply_funds_the_live_rail_while_ports_start_switching_feeds() {
        let attached = PortDemand {
            attached: true,
            ..Default::default()
        };
        let host = host_limit(1500).unwrap();
        let input_mw = 25_568;
        let plan = allocate(
            input_mw,
            19_400,
            Some(host),
            Some(host),
            [PortLoad {
                supply: Supply::HostPresence,
                demand: attached,
                ..Default::default()
            }; 5],
        );
        assert_eq!(plan.tier, Some(host));
        assert_eq!(plan.stage_mw, input_mw - host.cost_mw());
        assert_eq!(
            plan.shares
                .iter()
                .filter(|g| matches!(g, Grant::External { .. }))
                .count(),
            4
        );
        assert_eq!(plan.shares[4], Grant::Presence);
    }

    #[test]
    fn the_supply_and_host_both_have_to_cover_the_tier() {
        assert_eq!(presence_limit(3000, 0), None);
        assert_eq!(presence_limit(3000, 3073).unwrap().upper_ma, 170);
        assert_eq!(presence_limit(3000, 3074).unwrap().upper_ma, 550);
        assert_eq!(presence_limit(3000, 8104).unwrap().upper_ma, 1450);
        assert_eq!(presence_limit(3000, 11_000).unwrap().upper_ma, 1890);
        assert_eq!(presence_limit(1500, 11_000).unwrap().upper_ma, 550);
        assert_eq!(presence_limit(0, 11_000), None);
    }

    #[test]
    fn input_loss_explains_only_a_low_converter_output() {
        let collapsed = |supply, vbus, bus| lost_input(supply, 5000, vbus, bus);
        assert!(collapsed(Supply::External, Some(184), Some(5968)));
        assert!(lost_input(Supply::External, 9000, Some(5000), Some(5968)));
        assert!(!collapsed(Supply::HostPresence, Some(474), Some(0)));
        for bus in [Some(MIN_BUS_MV), Some(20_000), None] {
            assert!(!collapsed(Supply::External, Some(184), bus));
        }
        for vbus in [Some(5000), Some(6100), None] {
            assert!(!collapsed(Supply::External, vbus, Some(5968)));
        }
    }

    #[test]
    fn a_live_protector_fault_is_distinct_from_the_discharging_bus_on_removal() {
        for mv in [756, 5470, 5980] {
            assert!(!input_fault(true, Some(mv)));
        }
        for mv in [Some(7000), Some(9000), Some(20_000), None] {
            assert!(input_fault(true, mv));
            assert!(!input_fault(false, mv));
        }
    }
}
