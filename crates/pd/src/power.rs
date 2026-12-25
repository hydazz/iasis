//! Allocate the external supply across the target ports.

use usbpd::protocol_layer::message::data::request::FixedVariableSupply;

use crate::{
    cable::Cable,
    source::{Contract, Offers},
};

/// Modeled resistance from the power input to the protected bus.
pub(crate) const INPUT_MOHM: u32 = 60;

/// Bus power for the converters from a qualified fixed input. `input_mv` is the
/// voltage the gear is budgeted to hold at the input connector. Contracts are charged at
/// the bus through [`Contract::cost_mw`].
pub fn power_budget_mw(input_mv: u16, current_50ma: u8, side_power: bool) -> u32 {
    let ma = u32::from(current_50ma) * 50;
    let bus_mv = u32::from(input_mv).saturating_sub((ma * INPUT_MOHM).div_ceil(1000));
    let bus_mw = bus_mv * ma / 1000;
    // 3 W board and UI at 5 V, 92.4% logic buck, 150 mW bus quiescent.
    let logic_mw = (3000_u32 * 1000).div_ceil(924) + 150;
    bus_mw.saturating_sub(logic_mw + if side_power { 35_000 } else { 0 })
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DemandState {
    #[default]
    Unknown,
    /// The sink hasn't answered a PD offer.
    Silent,
    /// The sink chose this contract when it was offered more.
    Satisfied(Contract),
    /// The sink took all of a 3 A rail with a more powerful one on offer. Keep its share for
    /// when it wakes, but a preference for the port can't give it more than this.
    Resting(Contract),
    AtLimit,
}

/// What a request says about the sink's demand.
enum Ask {
    /// Less than its offer at that voltage.
    Less(Contract),
    /// All its share allows, or more.
    More(Contract),
    /// All of a rail at the port's 3 A limit, with a more powerful one on offer. A larger
    /// share can't raise that rail. Macs ask for 5 V / 3 A while asleep.
    Rest(Contract),
}

/// Read demand from the contract a request makes, its Capability Mismatch bit and the offers
/// the sink actually received.
fn ask(offers: &Offers, request: FixedVariableSupply) -> Option<Ask> {
    let position = request.object_position();
    let offer = offers.get(position)?;
    let contract = crate::fixed_contract(offers, request).ok()?;
    let offered_ma = offer.raw_max_current() * 10;
    let full = contract.limit_ma >= offered_ma;
    Some(if !full && !request.capability_mismatch() {
        Ask::Less(contract)
    } else if full && offered_ma >= 3000 && !offers.highest(position) {
        Ask::Rest(contract)
    } else {
        Ask::More(contract)
    })
}

/// Offers follow demand and the sink replies to every offer. Remember the replies that raised
/// an offer cut to the sink's own request, so the same reply can't cut and raise it forever.
#[derive(Clone, Copy, Default)]
pub struct SinkDemand {
    state: DemandState,
    /// Wanted more than an offer cut to this request. Never cut one that far again.
    refused: Option<Contract>,
    /// Took the spare step above this request. That can be new demand, so it earns a larger
    /// offer, but only once.
    probed: Option<Contract>,
}

impl SinkDemand {
    pub fn accept(&mut self, offers: &Offers, request: FixedVariableSupply) {
        match ask(offers, request) {
            Some(Ask::Less(contract)) if !self.refuses(contract) => {
                self.state = DemandState::Satisfied(contract);
            }
            Some(Ask::Rest(contract)) if !self.refuses(contract) => {
                if !matches!(self.state, DemandState::Satisfied(wanted) if wanted.cost_mw() >= contract.cost_mw())
                {
                    self.state = DemandState::Resting(contract);
                }
            }
            Some(Ask::More(contract)) => {
                if let DemandState::Satisfied(wanted) | DemandState::Resting(wanted) = self.state
                    && offers.only_hold(wanted)
                {
                    if request.capability_mismatch() || contract.millivolts != wanted.millivolts {
                        self.refused = Some(wanted);
                    } else if self.probed.replace(wanted) == Some(wanted) {
                        return;
                    }
                }
                self.state = DemandState::AtLimit;
            }
            Some(_) => self.state = DemandState::AtLimit,
            None => {}
        }
    }

    fn refuses(&self, contract: Contract) -> bool {
        self.refused
            .is_some_and(|refused| contract.nominal_mw() >= refused.nominal_mw())
    }

    pub fn state(&self) -> DemandState {
        self.state
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Grant {
    #[default]
    Off,
    /// An attached port needs its peers to negotiate down.
    Waiting,
    /// Reductions already accepted by peers will fund this start once enforced.
    Settling,
    /// Host-powered attachment with a 0 mA PD offer.
    Presence,
    External {
        /// Power budget for the next advertisement.
        mw: u32,
        /// What the sink can draw without PD if the port starts or its current rises now.
        start: Contract,
    },
}

impl Grant {
    pub fn waiting(self) -> bool {
        matches!(self, Self::Waiting | Self::Settling)
    }

    /// PD can start before the port has applied a lower Rp. The first 5 V PDO
    /// must still cover the current on CC. That current is already reserved.
    pub fn offers(
        self,
        input_mv: u16,
        unconstrained: bool,
        cable: Cable,
        limit_watts: Option<u8>,
        rp_ma: u16,
    ) -> Offers {
        let Self::External { mw, .. } = self else {
            return Offers::default();
        };
        let rp = Contract::usb(5000, rp_ma);
        let offers = crate::fixed_offers(mw.max(rp.cost_mw()), input_mv, unconstrained, cable);
        match limit_watts {
            Some(watts) => offers.rated((u32::from(watts) * 1000).max(rp.nominal_mw())),
            None => offers,
        }
    }
}

/// Return to reserving the full offer only once the grant covers both the last list the
/// sink may have received and any replacement in flight.
#[derive(Clone, Copy, Debug, Default)]
pub struct ContractHold(bool);

impl ContractHold {
    pub fn update(&mut self, protect: bool, sent_mw: u32, sending_mw: u32, grant_mw: u32) {
        self.0 = protect || (self.0 && sent_mw.max(sending_mw) > grant_mw);
    }

    pub fn active(self) -> bool {
        self.0
    }
}

/// What this port must retain while the pool is redistributed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Reservation {
    /// Reserve the largest offer the sink could have seen.
    #[default]
    Offers,
    /// Only the contract is enforceable. Reject an unfunded request from a stale offer.
    Contract,
    /// Keep this contract ahead of ordinary commitments when capacity drops.
    Continuous,
    /// Fixed output admitted at this bus cost, without CC or a USB starting allowance.
    Supply(u32),
}

impl Reservation {
    pub fn continuous(self) -> bool {
        matches!(self, Self::Continuous | Self::Supply(_))
    }

    fn contract_only(self) -> bool {
        matches!(self, Self::Contract | Self::Continuous)
    }

    pub fn supply_mw(self) -> Option<u32> {
        match self {
            Self::Supply(mw) => Some(mw),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PortDemand {
    pub attached: bool,
    /// What the sink can draw. Before its first RDO, this is its Type-C current. None while
    /// the port is off.
    pub active: Option<Contract>,
    /// Accepted request until the new limit takes effect. Reserve the larger contract.
    pub pending: Option<Contract>,
    /// The most expensive profile the sink may have received.
    pub advertised_mw: u32,
    /// An offer being sent. Fund it before it reaches the sink.
    pub offering_mw: u32,
    pub demand: DemandState,
    /// A 5 A cable raises the port's largest profile.
    pub cable: Cable,
    /// Desired power budget after everyone's starting allowance is funded.
    pub priority_mw: u32,
    /// Cost of a proposed supply. Allow peers to negotiate down without
    /// withdrawing their contracts or switching this output.
    pub requested_mw: u32,
    /// Ceiling for new offers. An existing commitment can cost more until renegotiated.
    pub limit_mw: Option<u32>,
    pub reservation: Reservation,
}

impl PortDemand {
    /// Reserve a direct output while the old USB path opens. A stale offer
    /// that the sink could no longer claim must not become payable again.
    pub fn into_supply(mut self, attached: bool, cost_mw: u32) -> Self {
        if self.reservation.contract_only() {
            self.advertised_mw = 0;
            self.offering_mw = 0;
        }
        self.attached = attached;
        self.reservation = Reservation::Supply(cost_mw);
        self
    }

    fn contract(self) -> Option<Contract> {
        match (self.active, self.pending) {
            (Some(active), Some(pending)) if pending.cost_mw() > active.cost_mw() => Some(pending),
            (Some(active), _) => Some(active),
            (None, pending) => pending,
        }
    }

    fn contract_mw(self) -> u32 {
        self.contract().map_or(0, Contract::cost_mw)
    }

    /// Protect an explicit hold and the first offer during discovery. Once a
    /// sink is silent we can change Rp without disconnecting it, just as a
    /// contracted sink can be offered less through PD.
    fn fixed_mw(self) -> u32 {
        if self.reservation.contract_only() {
            self.contract_mw()
        } else if self.demand == DemandState::Unknown {
            self.contract_mw().min(self.limit_mw.unwrap_or(u32::MAX))
        } else {
            0
        }
    }

    /// The larger of the live offer and the contract stays reserved through renegotiation.
    /// A protected port can refuse an unfunded offer and reserve only its contract.
    /// A powered USB port holds at least the default its smallest offer needs.
    pub fn held_mw(self) -> u32 {
        let committed = self.committed_mw();
        if self.reservation.contract_only() {
            committed
        } else {
            committed.max(self.offering_mw)
        }
    }

    fn committed_mw(self) -> u32 {
        let advertised = if self.reservation.contract_only() {
            0
        } else {
            self.advertised_mw
        };
        let start = match self.reservation.supply_mw() {
            Some(mw) if self.attached => mw,
            Some(_) => 0,
            None if self.active.is_some() => Contract::USB_DEFAULT.cost_mw(),
            None => 0,
        };
        self.contract_mw().max(advertised).max(start)
    }

    /// Report commitments and funded starts. An offer in flight is provisional.
    pub fn reserved_mw(self, admitted: bool) -> u32 {
        let committed = self.committed_mw();
        if self.attached && admitted && self.reservation.supply_mw().is_none() {
            committed.max(Contract::USB_DEFAULT.cost_mw())
        } else {
            committed
        }
    }
}

/// Ports the pool can start at their default USB load.
pub fn capacity(pool_mw: u32) -> u8 {
    (pool_mw / Contract::USB_DEFAULT.cost_mw()).min(5) as u8
}

/// Find the highest equal share that fits after applying every floor and cap.
fn fair_shares(budget: u32, floors: [u32; 5], caps: [u32; 5]) -> [u32; 5] {
    let shares = |level: u32| core::array::from_fn(|i| level.clamp(floors[i], caps[i]));
    let mut low = 0;
    let mut high = caps.into_iter().max().unwrap_or(0).min(budget);
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        if shares(mid)
            .iter()
            .try_fold(budget, |remaining, &mw| remaining.checked_sub(mw))
            .is_some()
        {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    shares(low)
}

fn commitments(pool_mw: u32, ports: &[PortDemand; 5], held: [u32; 5]) -> ([usize; 5], [u32; 5]) {
    let mut order = [0, 1, 2, 3, 4];
    order.sort_unstable_by_key(|&i| {
        let port = ports[i];
        (!port.reservation.continuous(), held[i] == 0, held[i], i)
    });
    let mut reserved = [0; 5];
    let mut remaining = pool_mw;
    for i in order {
        if ports[i].attached && held[i] <= remaining {
            reserved[i] = held[i];
            remaining -= held[i];
        }
    }
    (order, reserved)
}

/// What the allocator can actually preserve if the shared rail gives way.
pub fn continuous_mw(pool_mw: u32, ports: &[PortDemand; 5]) -> u32 {
    let (_, reserved) = commitments(pool_mw, ports, ports.map(PortDemand::held_mw));
    ports
        .iter()
        .zip(reserved)
        .filter(|(port, _)| port.reservation.continuous())
        .map(|(_, mw)| mw)
        .sum()
}

/// Allocate the next PD offers and Type-C currents within the power budget. A lower
/// grant requests renegotiation. Keep the old reservation until the lower limit takes
/// effect. If the budget falls, keep protected contracts first and retain smaller commitments
/// within each group. A port that has left keeps its reservation until its switch opens, but
/// takes no attached port's place.
pub fn allocate(pool_mw: u32, input_mv: u16, ports: [PortDemand; 5]) -> [Grant; 5] {
    let start = Contract::USB_DEFAULT.cost_mw();
    let shared_min = Contract::SHARED_MIN.cost_mw();
    // A limit can't lift a port above what its cable carries.
    let ceilings = ports.map(|port| {
        let most = crate::source::max_port_cost_mw(input_mv, port.cable);
        (most, port.limit_mw.map_or(most, |limit| limit.min(most)))
    });
    let held = ports.map(PortDemand::held_mw);
    let (order, reserved) = commitments(pool_mw, &ports, held);

    let mut floors = [0; 5];
    let mut caps = [0; 5];
    let mut floored = 0;
    for i in order {
        let port = ports[i];
        if !port.attached || held[i] != reserved[i] {
            continue;
        }
        if let Reservation::Supply(mw) = port.reservation {
            floors[i] = mw;
            caps[i] = mw;
            floored += mw;
            continue;
        }
        let floor = start.max(port.fixed_mw());
        if floored + floor > pool_mw {
            continue;
        }
        floored += floor;
        floors[i] = floor;
        let wanted = match port.demand {
            DemandState::Satisfied(wanted) => {
                crate::source::holding_mw(wanted, input_mv, port.cable)
            }
            // Count the current already in use as demand. Otherwise it would
            // fall as soon as we consumed the spare power that raised it.
            DemandState::Silent => {
                Contract::type_c(port.priority_mw.max(port.contract_mw())).cost_mw()
            }
            _ => ceilings[i].0,
        };
        let offered = port.advertised_mw.max(port.offering_mw);
        let usable = if port.reservation.contract_only() && offered > 0 {
            offered
        } else {
            u32::MAX
        };
        caps[i] = wanted
            .max(shared_min)
            .min(usable)
            .min(ceilings[i].1)
            .max(floor);
    }
    // Only the increase over each live output needs room. Keep funding every
    // commitment until the lower offers and current limits take effect.
    let requested = ports
        .iter()
        .zip(held)
        .map(|(port, mw)| port.requested_mw.saturating_sub(mw))
        .sum();
    let available = pool_mw.saturating_sub(requested).max(floored);
    // A preference must never affect admission or turn a partial increase into
    // a mandatory start. Competing preferences share the available surplus.
    let mut preferred = floors;
    if ports.iter().any(|port| port.priority_mw > 0) {
        // Give attached ports their shared charging minimum before preferences
        // when the group can support it. Empty sockets have no standing claim.
        let minima = core::array::from_fn(|i| shared_min.clamp(floors[i], caps[i]));
        if minima.iter().sum::<u32>() <= available {
            preferred = minima;
        }
        let goals = core::array::from_fn(|i| {
            let port = ports[i];
            // Don't displace peers for power a resting sink declined.
            let mut goal = port.priority_mw;
            if goal > 0
                && let DemandState::Resting(contract) = port.demand
            {
                goal = goal.min(crate::source::holding_mw(contract, input_mv, port.cable));
            }
            goal.clamp(preferred[i], caps[i])
        });
        preferred = fair_shares(available, preferred, goals);
    }
    let mut targets = fair_shares(available, preferred, caps);
    // A sink without PD can only use the Type-C current its share covers in full.
    for i in 0..5 {
        if floors[i] > 0
            && ports[i].reservation.supply_mw().is_none()
            && ports[i].demand == DemandState::Silent
        {
            caps[i] = Contract::type_c(targets[i]).cost_mw().max(floors[i]);
            preferred[i] = preferred[i].min(caps[i]);
        }
    }
    targets = fair_shares(available, preferred, caps);

    // Deduct every live commitment, including withdrawn ports whose switches have yet to
    // open. Fund new starts from the remainder before increasing other offers.
    let free = pool_mw.saturating_sub(held.iter().sum());
    let needs: [u32; 5] = core::array::from_fn(|i| targets[i].saturating_sub(reserved[i]));
    let mut starts = [0; 5];
    let mut started = 0;
    for i in order {
        let missing = floors[i].saturating_sub(reserved[i]).min(needs[i]);
        if started + missing <= free {
            starts[i] = missing;
            started += missing;
        }
    }
    let shares = fair_shares(free, starts, needs);

    // Share unused power among sinks that haven't answered PD. They can still use
    // a higher Type-C current.
    let spare = (free - shares.iter().sum::<u32>()).saturating_sub(requested);
    let unanswered: [u32; 5] = core::array::from_fn(|i| {
        if floors[i] > 0
            && ports[i].reservation.supply_mw().is_none()
            && ports[i].demand == DemandState::Silent
        {
            ceilings[i].1.saturating_sub(targets[i])
        } else {
            0
        }
    });
    let extra = fair_shares(spare, [0; 5], unanswered);

    // Count additional starts that accepted reductions will fund. Outstanding offers
    // and starts already granted still have first claim on the pool.
    let mut after = held;
    for (mw, mut port) in after.iter_mut().zip(ports) {
        if port.attached
            && let Some(target) = port.pending.take()
        {
            port.active = Some(target);
            *mw = port.held_mw();
        }
    }
    let mut settling = capacity(pool_mw.saturating_sub(started + after.iter().sum::<u32>()));
    let mut grants = [Grant::Off; 5];
    for i in order {
        if floors[i] == 0 {
            continue;
        }
        let mw = targets[i].min(reserved[i] + shares[i]) + extra[i];
        grants[i] = if mw >= start || ports[i].reservation.supply_mw().is_some() {
            Grant::External {
                mw,
                start: Contract::type_c(mw),
            }
        } else if settling > 0 {
            settling -= 1;
            Grant::Settling
        } else {
            Grant::Waiting
        };
    }
    grants
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Budget voltage of a 20 V gear.
    const INPUT_MV: u16 = 19_400;
    /// Budget voltage of a 9 V gear.
    const LOW_INPUT_MV: u16 = 8730;

    fn sink() -> PortDemand {
        PortDemand {
            attached: true,
            demand: DemandState::Unknown,
            ..Default::default()
        }
    }

    fn contract(millivolts: u16, milliamps: u16) -> Contract {
        Contract::usb(millivolts, milliamps)
    }

    fn shares(pool_mw: u32, input_mv: u16, ports: [PortDemand; 5]) -> [u32; 5] {
        allocate(pool_mw, input_mv, ports).map(|grant| match grant {
            Grant::External { mw, .. } => mw,
            _ => 0,
        })
    }

    fn advertised(grant: u32) -> u32 {
        crate::fixed_offers(grant, INPUT_MV, false, Cable::Standard).cost_mw()
    }

    #[test]
    fn priority_funds_usable_current_before_and_after_a_request() {
        let mut ports = [sink(); 5];
        ports[0].demand = DemandState::Silent;
        let full = contract(5000, 3000).cost_mw();
        for (watts, expected) in [(10, 1500), (15, 3000), (40, 3000)] {
            ports[0].priority_mw = crate::offer_budget_mw(INPUT_MV, watts);
            assert!(
                matches!(allocate(60_000, INPUT_MV, ports)[0], Grant::External { start, .. } if start.limit_ma == expected)
            );
        }

        // 15 W doesn't fit beside 2 peers, so they get what 1.5 A leaves.
        let mut scarce = [PortDemand::default(); 5];
        scarce[..3].copy_from_slice(&[ports[0], sink(), sink()]);
        scarce[0].priority_mw = crate::offer_budget_mw(LOW_INPUT_MV, 15);
        let [silent, peers @ ..] = shares(22_252, LOW_INPUT_MV, scarce);
        assert_eq!(silent, contract(5000, 1500).cost_mw());
        assert_eq!(peers[0], (22_252 - silent) / 2);

        let offers = crate::fixed_offers(40_000, INPUT_MV, false, Cable::Standard);
        let mut demand = SinkDemand::default();
        demand.accept(&offers, FixedVariableSupply(0x1004_b12c));
        ports[0].demand = demand.state();
        assert_eq!(shares(60_000, INPUT_MV, ports)[0], full);
        assert_eq!(shares(100_000, INPUT_MV, ports)[0], 20_000);
        let steps = u32::from(offers.get(4).unwrap().raw_max_current());
        demand.accept(
            &offers,
            FixedVariableSupply((4 << 28) | (steps << 10) | steps),
        );
        ports[0].demand = demand.state();
        // Priority can use the surplus after the other 4 shared minima.
        let minimum = Contract::SHARED_MIN.cost_mw();
        assert_eq!(
            shares(60_000, INPUT_MV, ports),
            [60_000 - 4 * minimum, minimum, minimum, minimum, minimum]
        );
        assert_eq!(shares(80_000, INPUT_MV, ports)[0], ports[0].priority_mw);
    }

    #[test]
    fn priority_shares_surplus_after_starts_and_cannot_spend_live_offers() {
        let mut ports = [sink(); 5];
        let pool = power_budget_mw(INPUT_MV, 94, false);
        let target = crate::offer_budget_mw(INPUT_MV, 30);
        assert_eq!(target, contract(15_000, 2000).cost_mw());
        ports[4].priority_mw = target;
        let peer = (pool - target) / 4;
        assert_eq!(
            shares(pool, INPUT_MV, ports),
            [peer, peer, peer, peer, target]
        );
        let start = Contract::USB_DEFAULT.cost_mw();
        assert_eq!(shares(5 * start, INPUT_MV, ports), [start; 5]);
        assert_eq!(shares(5 * start + 500, INPUT_MV, ports)[4], start + 500);
        ports[4].demand = DemandState::Satisfied(contract(5000, 1000));
        let preferred = shares(pool, INPUT_MV, ports);
        ports[4].priority_mw = 0;
        assert_eq!(preferred, shares(pool, INPUT_MV, ports));
        ports[4].demand = DemandState::AtLimit;
        ports[4].priority_mw = target;
        ports[0].priority_mw = target;
        assert_eq!(
            shares(5 * start + 500, INPUT_MV, ports),
            [start + 250, start, start, start, start + 250]
        );
        for port in &mut ports[..4] {
            port.advertised_mw = 20_000;
            port.priority_mw = 0;
        }
        assert_eq!(shares(pool, INPUT_MV, ports)[4], pool - 80_000);
        let active = contract(20_000, 1000);
        ports[0].active = Some(active);
        ports[0].reservation = Reservation::Continuous;
        assert_eq!(shares(pool, INPUT_MV, ports)[0], active.cost_mw());
    }

    #[test]
    fn a_limit_caps_unanswered_offers_and_a_live_type_c_current() {
        for input in [INPUT_MV, LOW_INPUT_MV] {
            let pool = power_budget_mw(input, 94, false);
            for watts in 5..=80 {
                let budget = crate::fixed_offers(u32::MAX, input, false, Cable::FiveAmp)
                    .limited_to(watts)
                    .cost_mw();
                let mut ports = [PortDemand::default(); 5];
                ports[0] = PortDemand {
                    cable: Cable::FiveAmp,
                    demand: DemandState::Silent,
                    limit_mw: Some(budget),
                    ..sink()
                };
                assert_eq!(shares(pool, input, ports)[0], budget);
                let offers =
                    crate::fixed_offers(budget, input, false, Cable::FiveAmp).limited_to(watts);
                assert_eq!(
                    offers.get(1).unwrap().raw_max_current(),
                    u16::from(watts.min(15)) * 20
                );
                for pdo in offers.iter() {
                    assert!(
                        u32::from(pdo.raw_voltage()) * u32::from(pdo.raw_max_current())
                            <= u32::from(watts) * 2000
                    );
                }
                ports[0].active = Some(Contract::TYPE_C[0]);
                let lowered = match watts {
                    0..8 => 900,
                    8..15 => 1500,
                    _ => 3000,
                };
                assert_eq!(start(allocate(pool, input, ports)[0]), Some(lowered));
                ports[0].reservation = Reservation::Continuous;
                assert_eq!(start(allocate(pool, input, ports)[0]), Some(3000));
            }
        }
    }

    #[test]
    fn protection_ends_only_when_outstanding_offers_fit_the_grant() {
        let mut hold = ContractHold::default();
        hold.update(false, 60_000, 0, 30_000);
        assert!(!hold.active());
        hold.update(true, 60_000, 0, 60_000);
        assert!(hold.active());
        hold.update(false, 60_000, 30_000, 30_000);
        assert!(hold.active());
        hold.update(false, 30_000, 45_000, 30_000);
        assert!(hold.active());
        hold.update(false, 30_000, 0, 30_000);
        assert!(!hold.active());
    }

    #[test]
    fn a_newcomer_shares_unused_watts_before_powered_peers_grow() {
        let pool = power_budget_mw(INPUT_MV, 94, false);
        let floor = Contract::USB_DEFAULT.cost_mw();
        let mut ports = [PortDemand::default(); 5];
        let held = contract(20_000, 1500);
        ports[0] = PortDemand {
            active: Some(held),
            advertised_mw: advertised(held.cost_mw()),
            demand: DemandState::AtLimit,
            ..sink()
        };
        ports[1] = sink();
        let grants = shares(pool, INPUT_MV, ports);
        assert!(grants[1] > floor);
        assert_eq!(grants[0], grants[1]);
        ports[1].demand = DemandState::Silent;
        let most = crate::max_port_cost_mw(INPUT_MV, Cable::Standard);
        let external = |mw| Grant::External {
            mw,
            start: Contract::TYPE_C[0],
        };
        assert_eq!(
            allocate(pool, INPUT_MV, ports),
            [
                external(most),
                external(pool - most),
                Grant::Off,
                Grant::Off,
                Grant::Off
            ]
        );
    }

    #[test]
    fn spare_power_follows_attachments_and_sink_demand() {
        let pool = 60_000;
        let mut ports = [PortDemand::default(); 5];
        ports[4] = sink();
        assert_eq!(shares(pool, INPUT_MV, ports), [0, 0, 0, 0, pool]);

        ports[2] = sink();
        assert_eq!(shares(pool, INPUT_MV, ports), [0, 0, pool / 2, 0, pool / 2]);
        ports[4].active = Some(Contract::USB_DEFAULT);
        ports[4].demand = DemandState::AtLimit;
        let satisfied = contract(5000, 1000);
        ports[2].active = Some(satisfied);
        ports[2].demand = DemandState::Satisfied(satisfied);
        // Keep 1.5 A available even if the last request was smaller.
        let holding = Contract::SHARED_MIN.cost_mw();
        assert_eq!(
            shares(pool, INPUT_MV, ports),
            [0, 0, holding, 0, pool - holding]
        );

        ports[2].attached = false;
        assert_eq!(
            shares(pool, INPUT_MV, ports),
            [0, 0, 0, 0, pool - satisfied.cost_mw()]
        );
        ports[2].active = None;
        assert_eq!(shares(pool, INPUT_MV, ports), [0, 0, 0, 0, pool]);
    }

    #[test]
    fn taking_a_spare_step_then_declining_more_converges_after_a_limit() {
        let pool = power_budget_mw(INPUT_MV, 94, false);
        let full = crate::fixed_offers(pool / 4, INPUT_MV, false, Cable::Standard);
        let usual = FixedVariableSupply(0x1303_20c8);
        let mut sink_demand = SinkDemand::default();
        let mut ports = [sink(); 5];
        ports[0] = PortDemand::default();
        for limited in [false, true] {
            sink_demand.accept(&full, usual);
            if limited {
                sink_demand.accept(&full.limited_to(10), usual);
            }
            for attempt in 0..3 {
                for port in &mut ports[2..] {
                    port.demand = sink_demand.state();
                }
                let grants = shares(pool, INPUT_MV, ports);
                let offers =
                    |i: usize| crate::fixed_offers(grants[i], INPUT_MV, false, Cable::Standard);
                assert!((260..=265).contains(&offers(1).get(4).unwrap().raw_max_current()));
                assert_eq!(offers(2).get(1).unwrap().raw_max_current(), 201);
                sink_demand.accept(&offers(2), FixedVariableSupply(0x1303_24c9));
                assert_eq!(
                    sink_demand.state() == DemandState::AtLimit,
                    !limited && attempt == 0
                );
                if sink_demand.state() == DemandState::AtLimit {
                    sink_demand.accept(&full, usual);
                }
            }
        }
        assert!(matches!(sink_demand.state(), DemandState::Satisfied(_)));
        sink_demand.accept(&full, FixedVariableSupply(0x1704_b12c));
        assert!(!matches!(sink_demand.state(), DemandState::Satisfied(_)));
    }

    /// How a recorded sink answers an offer.
    type Reply = fn(&Offers) -> u32;

    fn all_of(offers: &Offers, position: u8, mismatch: bool) -> u32 {
        let steps = u32::from(offers.get(position).unwrap().raw_max_current());
        (u32::from(position) << 28) | (u32::from(mismatch) << 26) | (steps << 10) | steps
    }

    #[test]
    fn offers_settle_at_every_priority() {
        let mac: Reply = |offers| all_of(offers, offers.iter().count() as u8, true);
        let phone: Reply = |offers| all_of(offers, 1, true);
        // Asks for 5 V / 2 A, but takes the spare step above it.
        let tablet: Reply = |offers| {
            if offers.get(1).unwrap().raw_max_current() == 201 {
                all_of(offers, 1, false)
            } else {
                0x1303_20c8
            }
        };
        // Draws 2.6 A at 9 V, but only from a 3 A offer.
        let roomy: Reply = |offers| {
            if offers.get(2).unwrap().raw_max_current() == 300 {
                0x2304_1104
            } else {
                all_of(offers, 2, true)
            }
        };
        let pool = power_budget_mw(INPUT_MV, 94, false);
        let settle = |reply: Reply, watts: u8, peers: usize| {
            let mut ports = [PortDemand::default(); 5];
            for peer in &mut ports[1..=peers] {
                *peer = PortDemand {
                    demand: DemandState::AtLimit,
                    ..sink()
                };
            }
            ports[0] = sink();
            if watts > 0 {
                ports[0].priority_mw = crate::offer_budget_mw(INPUT_MV, watts);
            }
            let mut demand = SinkDemand::default();
            let mut last = Offers::default();
            for _ in 0..7 {
                let grants = shares(pool, INPUT_MV, ports);
                let offers = crate::fixed_offers(grants[0], INPUT_MV, false, Cable::Standard);
                if offers == last {
                    return grants;
                }
                last = offers;
                demand.accept(&offers, FixedVariableSupply(reply(&offers)));
                ports[0].demand = demand.state();
            }
            panic!("still changing its offer at {watts} W beside {peers} peers");
        };
        for reply in [mac, phone, tablet, roomy] {
            for watts in (0..=80).step_by(5) {
                for peers in 0..5 {
                    settle(reply, watts, peers);
                }
            }
        }
        assert!(settle(roomy, 30, 4)[0] >= contract(9000, 3000).cost_mw());
        // It declined more than 15 W, so preferring it takes nothing from its peers.
        assert_eq!(settle(phone, 60, 4), [pool / 5; 5]);
        assert!(settle(tablet, 70, 4)[0] < contract(5000, 2010).cost_mw() + 500);
    }

    #[test]
    fn a_reply_to_more_headroom_does_not_withdraw_it_again() {
        let pool = power_budget_mw(INPUT_MV, 94, false);
        let mut ports = [PortDemand::default(); 5];
        ports[1] = sink();
        ports[4] = sink();
        for i in [1, 4] {
            ports[i].active = Some(contract(5000, 3000));
            ports[i].demand = DemandState::AtLimit;
        }

        let mut demand = SinkDemand::default();
        for (rdo, expected_ma) in [
            (0x2304_1104, 3000), // 2.6 A from a 3 A offer
            (0x2704_112c, 2610), // wants 3 A back
            (0x2704_b12c, 3000), // temporarily takes the full 3 A
            (0x2304_1104, 3000),
            (0x2304_1104, 3000),
            (0x2303_20c8, 3000), // sink requests 2 A on the same profiles
        ] {
            let offers = crate::fixed_offers(
                shares(pool, INPUT_MV, ports)[1],
                INPUT_MV,
                false,
                Cable::Standard,
            );
            assert_eq!((offers.raw()[1] & 0x3ff) * 10, expected_ma);
            demand.accept(&offers, FixedVariableSupply(rdo));
            ports[1].active =
                Some(crate::fixed_contract(&offers, FixedVariableSupply(rdo)).unwrap());
            ports[1].demand = demand.state();
        }
        // The least grant that leaves a step above 9 V 2 A.
        let offers = crate::fixed_offers(
            shares(pool, INPUT_MV, ports)[1],
            INPUT_MV,
            false,
            Cable::Standard,
        );
        assert_eq!((offers.raw()[1] & 0x3ff) * 10, 2010);
    }

    #[test]
    fn a_request_beyond_the_offers_says_nothing_of_demand() {
        let offers = crate::fixed_offers(u32::MAX, INPUT_MV, false, Cable::Standard);
        let mut demand = SinkDemand::default();
        // Invalid position 9 shares its low 3 bits with valid position 1.
        demand.accept(&offers, FixedVariableSupply((9 << 28) | (300 << 10) | 300));
        assert_eq!(demand.state(), DemandState::Unknown);
        demand.accept(&offers, FixedVariableSupply((1 << 28) | (300 << 10) | 300));
        assert_eq!(demand.state(), DemandState::Resting(contract(5000, 3000)));
    }

    #[test]
    fn a_request_with_no_maximum_is_read_by_its_operating_current() {
        // USB PD 3.2 deprecates the maximum field and tells a source to ignore it.
        let offers = crate::fixed_offers(
            crate::offer_budget_mw(INPUT_MV, 30),
            INPUT_MV,
            false,
            Cable::Standard,
        );
        let mut demand = SinkDemand::default();
        demand.accept(&offers, FixedVariableSupply((4 << 28) | (150 << 10)));
        assert_eq!(demand.state(), DemandState::AtLimit);
        demand.accept(&offers, FixedVariableSupply((4 << 28) | (100 << 10)));
        assert_eq!(
            demand.state(),
            DemandState::Satisfied(contract(20_000, 1000))
        );
    }

    #[test]
    fn five_connected_macs_can_each_request_the_port_limit_at_5_v() {
        let pool = power_budget_mw(INPUT_MV, 94, false);
        let each = shares(pool, INPUT_MV, [sink(); 5]);
        assert_eq!(each, [pool / 5; 5]);
        for share in each {
            let objects = crate::source::fixed_offers(share, INPUT_MV, false, Cable::Standard);
            assert_eq!(
                objects.raw().map(|p| (p & 0x3ff) * 10),
                [3000, 1850, 1110, 830]
            );
            let rdo = (1 << 28) | (300 << 10) | 300;
            let accepted =
                crate::source::fixed_contract(&objects, FixedVariableSupply(rdo)).unwrap();
            assert_eq!(accepted, contract(5000, 3000));
            assert!(accepted.permitted(share, INPUT_MV));
        }
        assert!(contract(5000, 3000).cost_mw() * 5 <= pool);

        let mut alone = [PortDemand::default(); 5];
        alone[2] = sink();
        let largest = contract(20_000, 3000).cost_mw();
        assert_eq!(shares(pool, INPUT_MV, alone), [0, 0, largest, 0, 0]);
    }

    #[test]
    fn a_satisfied_sink_meets_a_newcomer_at_the_level_and_regains_what_it_leaves() {
        let first = contract(20_000, 2400);
        let pool = power_budget_mw(INPUT_MV, 94, false);
        let mut ports = [PortDemand::default(); 5];
        ports[0] = sink();
        ports[0].active = Some(first);
        ports[0].demand = DemandState::Satisfied(first);
        let alone = shares(pool, INPUT_MV, ports);
        assert_eq!(
            alone[0],
            crate::source::holding_mw(first, INPUT_MV, Cable::Standard)
        );
        ports[0].advertised_mw = advertised(alone[0]);
        ports[1] = sink();
        let asked = shares(pool, INPUT_MV, ports);
        assert_eq!(asked, [pool / 2, pool - ports[0].held_mw(), 0, 0, 0]);
        let offers = crate::fixed_offers(asked[0], INPUT_MV, false, Cable::Standard);
        let ma = offers.get(4).unwrap().raw_max_current() * 10;
        ports[0].active = Some(contract(20_000, ma));
        ports[0].advertised_mw = advertised(asked[0]);
        ports[0].demand = DemandState::AtLimit;
        assert_eq!(shares(pool, INPUT_MV, ports)[1], pool / 2);
        let small = contract(9000, 1500);
        ports[1].active = Some(small);
        ports[1].demand = DemandState::Satisfied(small);
        let holding = crate::source::holding_mw(small, INPUT_MV, Cable::Standard);
        let regained = crate::max_port_cost_mw(INPUT_MV, Cable::Standard).min(pool - holding);
        assert_eq!(shares(pool, INPUT_MV, ports)[..2], [regained, holding]);
        assert!(regained > first.cost_mw());
    }

    #[test]
    fn a_newcomer_uses_released_power_even_without_pd() {
        let pool = power_budget_mw(INPUT_MV, 94, false);
        let starting = Contract::USB_DEFAULT.cost_mw();
        let mut ports = [PortDemand::default(); 5];
        for (i, grant) in [
            (0, contract(20_000, 1040)),
            (1, contract(5000, 3000)),
            (3, contract(15_000, 1380)),
        ] {
            ports[i] = PortDemand {
                active: Some(grant),
                demand: DemandState::AtLimit,
                ..sink()
            };
        }
        let disconnected = shares(pool, INPUT_MV, ports);
        let advertise = |ports: &mut [PortDemand; 5], grants: [u32; 5]| {
            for i in [0, 1, 3] {
                ports[i].advertised_mw = advertised(grants[i]);
            }
        };
        advertise(&mut ports, disconnected);

        ports[2] = sink();
        let asked = shares(pool, INPUT_MV, ports);
        assert_eq!(asked, [pool / 4, pool / 4, 0, pool / 4, 0]);
        // The 5 V sink already drew less than its new offer. Only the excess reservation is
        // free.
        advertise(&mut ports, asked);
        let still_held: u32 = [0, 1, 3].map(|i| ports[i].held_mw()).iter().sum();
        let started = shares(pool, INPUT_MV, ports)[2];
        assert!(started >= starting && started <= pool - still_held);
        for i in [0, 1, 3] {
            let rail = ports[i].active.unwrap().millivolts;
            let offers = crate::fixed_offers(asked[i], INPUT_MV, false, Cable::Standard);
            let position = [5000, 9000, 15_000, 20_000]
                .iter()
                .position(|&mv| mv == rail);
            let ma = offers
                .get(position.unwrap() as u8 + 1)
                .unwrap()
                .raw_max_current()
                * 10;
            ports[i].active = Some(contract(rail, ma));
        }
        assert_eq!(shares(pool, INPUT_MV, ports)[2], pool / 4);

        let held = ports[3].active;
        ports[3].active = Some(contract(5000, 3000));
        assert_eq!(shares(pool, INPUT_MV, ports)[2], pool / 4);
        ports[3].active = held;

        ports[2].active = Some(Contract::USB_DEFAULT);
        ports[2].demand = DemandState::Silent;
        let grants = allocate(pool, INPUT_MV, ports);
        assert_eq!(start(grants[2]), Some(1500));
        let grants = shares(pool, INPUT_MV, ports);
        for i in [0, 1, 3] {
            assert!(grants[i] > pool / 4);
        }
    }

    #[test]
    fn a_first_full_power_request_can_redistribute_without_mismatch() {
        // The pool leaves the newcomer the recorded 20 V / 340 mA beside a 20 V / 3 A peer.
        let pool = contract(20_000, 3000).cost_mw() + contract(5000, 1360).cost_mw();
        let mut ports = [PortDemand::default(); 5];
        ports[0] = PortDemand {
            active: Some(contract(20_000, 3000)),
            demand: DemandState::AtLimit,
            ..sink()
        };
        ports[1] = sink();
        let initial = shares(pool, INPUT_MV, ports);
        let offers = crate::fixed_offers(initial[1], INPUT_MV, false, Cable::Standard);
        let rdo = 0x4300_8822; // 20 V / 340 mA, Capability Mismatch clear.
        let request = crate::fixed_contract(&offers, FixedVariableSupply(rdo)).unwrap();
        let mut demand = SinkDemand::default();
        demand.accept(&offers, FixedVariableSupply(rdo));
        ports[1].demand = demand.state();
        ports[1].active = Some(request);
        let cut = shares(pool, INPUT_MV, ports);
        assert_eq!(cut, [pool / 2, initial[1], 0, 0, 0]);
        let level = crate::fixed_offers(cut[0], INPUT_MV, false, Cable::Standard);
        let ma = level.get(4).unwrap().raw_max_current() * 10;
        ports[0].pending = Some(contract(20_000, ma));
        assert_eq!(shares(pool, INPUT_MV, ports), cut);
        ports[0].active = ports[0].pending.take();
        assert_eq!(shares(pool, INPUT_MV, ports), [pool / 2, pool / 2, 0, 0, 0]);
    }

    /// A port without PD, after it starts with `start`.
    fn silent(start: Contract) -> PortDemand {
        PortDemand {
            active: Some(start),
            demand: DemandState::Silent,
            ..sink()
        }
    }

    fn start(grant: Grant) -> Option<u16> {
        match grant {
            Grant::External { start, .. } => Some(start.limit_ma),
            _ => None,
        }
    }

    #[test]
    fn discovery_starts_at_the_highest_funded_type_c_current() {
        for (input_mv, current_50ma, milliamps) in [
            (INPUT_MV, 94, 3000),
            (11_640, 60, 3000),
            (LOW_INPUT_MV, 60, 3000),
            (LOW_INPUT_MV, 44, 1500),
            (LOW_INPUT_MV, 20, 900),
        ] {
            let pool = power_budget_mw(input_mv, current_50ma, false);
            let mut ports = [PortDemand::default(); 5];
            ports[0] = sink();
            let Grant::External { mw, start: level } = allocate(pool, input_mv, ports)[0] else {
                panic!("{input_mv} mV: the port can't start");
            };
            assert_eq!(level, contract(5000, milliamps));
            assert!(mw >= level.cost_mw());

            // Until discovery completes peers cannot take the initial allowance.
            ports[0].active = Some(level);
            for joining in 1..5 {
                ports[joining] = sink();
                let grant = allocate(pool, input_mv, ports)[0];
                assert_eq!(start(grant), Some(milliamps));
            }
        }
    }

    #[test]
    fn lower_rp_before_reusing_the_power() {
        let pool = power_budget_mw(INPUT_MV, 60, false);
        let full = Contract::TYPE_C[0];
        let mut ports = [sink(); 5];
        ports[..3].fill(silent(full));
        let grants = allocate(pool, INPUT_MV, ports);
        assert_eq!(grants.map(start)[..3], [Some(1500); 3]);
        assert_eq!(grants[3..], [Grant::Waiting; 2]);
        for port in &mut ports[..3] {
            port.pending = Some(Contract::SHARED_MIN);
            assert_eq!(port.held_mw(), full.cost_mw());
        }
        assert_eq!(allocate(pool, INPUT_MV, ports)[3..], [Grant::Settling; 2]);
        // Only 1 reduction has been enforced. Don't count the others.
        ports[0] = silent(Contract::SHARED_MIN);
        let released = pool - 2 * full.cost_mw() - Contract::SHARED_MIN.cost_mw();
        assert!(shares(pool, INPUT_MV, ports)[3..].iter().sum::<u32>() <= released);
        for port in &mut ports[1..3] {
            *port = silent(Contract::SHARED_MIN);
        }
        assert!(
            allocate(pool, INPUT_MV, ports)
                .map(start)
                .iter()
                .all(|&ma| ma >= Some(1500))
        );
    }

    #[test]
    fn non_pd_starts_share_the_pool_with_attached_devices() {
        let start_all = |pool, input_mv, together| {
            let mut ports = [PortDemand::default(); 5];
            for first in core::iter::once(0).chain(together..5) {
                let count = if first == 0 { together } else { 1 };
                ports[first..first + count].fill(sink());
                for attempt in 0..10 {
                    let grants = allocate(pool, input_mv, ports);
                    // No budget can rely on a reduction that hasn't happened yet.
                    let booked: u32 = ports
                        .iter()
                        .zip(grants)
                        .map(|(port, grant)| {
                            let held = port.held_mw();
                            match grant {
                                Grant::External { mw, start } => {
                                    assert!(start.cost_mw() <= mw);
                                    held.max(mw)
                                }
                                _ => {
                                    assert!(port.active.is_none());
                                    held
                                }
                            }
                        })
                        .sum();
                    assert!(booked <= pool, "{pool}: {booked}");
                    for (port, grant) in ports.iter_mut().zip(grants) {
                        if let Grant::External { start, .. } = grant {
                            *port = silent(start);
                        }
                    }
                    if allocate(pool, input_mv, ports).map(start) == grants.map(start) {
                        break;
                    }
                    assert!(attempt < 9, "{pool}, {together} together: {grants:?}");
                }
            }
            ports.map(|port| port.active.map(|c| c.limit_ma))
        };
        for together in 1..=5 {
            let weak = power_budget_mw(LOW_INPUT_MV, 60, false);
            assert_eq!(
                start_all(weak, LOW_INPUT_MV, together),
                [Some(900), Some(900), Some(900), Some(900), None]
            );
            for pool in (Contract::USB_DEFAULT.cost_mw()..100_000)
                .step_by(499)
                .chain([power_budget_mw(INPUT_MV, 60, false)])
            {
                let levels = start_all(pool, INPUT_MV, together);
                assert_eq!(
                    levels.iter().flatten().count(),
                    usize::from(capacity(pool)),
                    "{pool}, {together}: {levels:?}"
                );
                if pool >= 5 * Contract::SHARED_MIN.cost_mw() {
                    assert!(
                        levels.iter().all(|&ma| ma >= Some(1500)),
                        "{pool}: {levels:?}"
                    );
                }
                if pool >= 5 * Contract::TYPE_C[0].cost_mw() {
                    assert_eq!(levels, [Some(3000); 5]);
                }
            }
        }
    }

    #[test]
    fn a_newcomer_starts_at_the_highest_current_already_funded() {
        let pool = power_budget_mw(INPUT_MV, 94, false);
        let offered = |mw| crate::fixed_offers(mw, INPUT_MV, false, Cable::Standard);
        let peer = |mw| {
            let ma = offered(mw).get(4).unwrap().raw_max_current() * 10;
            PortDemand {
                active: Some(contract(20_000, ma)),
                advertised_mw: advertised(mw),
                demand: DemandState::AtLimit,
                ..sink()
            }
        };
        // Four Macs hold the pool when a fifth device arrives.
        let mut ports = [peer(pool / 4); 5];
        ports[4] = sink();
        let newcomer = |ports: [PortDemand; 5]| {
            let grants = allocate(pool, INPUT_MV, ports);
            assert_eq!(shares(pool, INPUT_MV, ports)[..4], [pool / 5; 4]);
            grants[4]
        };
        for (moved, funded) in [None, None, Some(1500), Some(1500)].into_iter().enumerate() {
            assert_eq!(start(newcomer(ports)), funded, "{moved} moved");
            ports[moved] = peer(pool / 5);
        }
        assert_eq!(start(newcomer(ports)), Some(3000));

        // A protected port only needs its contract reserved.
        let mut ports = [PortDemand::default(); 5];
        let live = contract(20_000, 3000);
        ports[0] = PortDemand {
            reservation: Reservation::Continuous,
            ..peer(pool)
        };
        assert_eq!(ports[0].active, Some(live));
        ports[1] = peer(pool - live.cost_mw());
        ports[2] = sink();
        assert_eq!(allocate(pool, INPUT_MV, ports)[2], Grant::Waiting);
        let asked = shares(pool, INPUT_MV, ports);
        assert_eq!(asked[0], live.cost_mw());
        ports[1] = peer(asked[1]);
        assert_eq!(start(allocate(pool, INPUT_MV, ports)[2]), Some(1500));
    }

    #[test]
    fn the_first_offer_after_a_start_without_pd_covers_what_the_sink_draws() {
        for (input_mv, current_50ma) in [(INPUT_MV, 94), (INPUT_MV, 60), (LOW_INPUT_MV, 60)] {
            let pool = power_budget_mw(input_mv, current_50ma, false);
            for level in Contract::TYPE_C {
                let mut ports = [PortDemand {
                    active: Some(contract(5000, 500)),
                    demand: DemandState::AtLimit,
                    ..sink()
                }; 5];
                ports[3] = silent(level);
                if level.cost_mw() + 4 * Contract::USB_DEFAULT.cost_mw() > pool {
                    continue;
                }
                for demand in [DemandState::Silent, DemandState::Unknown] {
                    ports[3].demand = demand;
                    let grant = allocate(pool, input_mv, ports)[3];
                    let Grant::External { mw, .. } = grant else {
                        panic!()
                    };
                    let offers =
                        grant.offers(input_mv, false, Cable::Standard, None, level.limit_ma);
                    let ma = offers.get(1).unwrap().raw_max_current() * 10;
                    assert!(ma >= level.limit_ma, "{level:?} on {input_mv} mV: {ma} mA");
                    // The iPad 9 starts PD by asking for up to 2.55 A at 5 V.
                    if level.limit_ma == 3000 {
                        let request = FixedVariableSupply((1 << 28) | (255 << 10) | 255);
                        let funding = crate::Funding::External {
                            budget_mw: mw.max(ports[3].held_mw()),
                            input_mv,
                        };
                        assert_eq!(
                            crate::evaluate(&offers, request, funding, None),
                            Ok(contract(5000, 2550))
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_lower_limit_takes_effect_as_rp_falls_even_if_the_grant_is_stale() {
        for mw in [crate::offer_budget_mw(INPUT_MV, 5), 60_000] {
            let grant = Grant::External {
                mw,
                start: Contract::type_c(mw),
            };
            for (rp, expected_ma) in [(3000, 3000), (1500, 1500), (900, 1000), (0, 1000)] {
                let offers = grant.offers(INPUT_MV, false, Cable::Standard, Some(5), rp);
                assert_eq!(offers.get(1).unwrap().raw_max_current() * 10, expected_ma);
                assert!(offers.iter().all(|pdo| u32::from(pdo.raw_voltage())
                    * u32::from(pdo.raw_max_current())
                    <= u32::from(expected_ma) * 10));
                assert!(offers.cost_mw() <= mw.max(contract(5000, rp).cost_mw()));
            }
        }
    }

    #[test]
    fn a_five_amp_cable_raises_its_own_port_once_peers_are_funded() {
        // Apple 96 W.
        let pool = power_budget_mw(INPUT_MV, 94, false);
        let most = crate::max_port_cost_mw(INPUT_MV, Cable::FiveAmp);
        let standard = crate::max_port_cost_mw(INPUT_MV, Cable::Standard);
        let marked = PortDemand {
            cable: Cable::FiveAmp,
            ..sink()
        };
        let mut ports = [PortDemand::default(); 5];
        ports[0] = marked;
        assert_eq!(shares(pool, INPUT_MV, ports), [most, 0, 0, 0, 0]);
        for demand in [DemandState::AtLimit, DemandState::Silent] {
            ports[0].demand = demand;
            assert_eq!(shares(pool, INPUT_MV, ports)[0], most);
        }
        ports[0].cable = Cable::Standard;
        assert_eq!(shares(pool, INPUT_MV, ports)[0], standard);
        // A 20 V supply funds it from 4.5 A.
        assert!(power_budget_mw(INPUT_MV, 90, false) >= most);
        assert!(power_budget_mw(INPUT_MV, 89, false) < most);

        // A sink that settles between 3 and 4 A keeps one step above its contract.
        let wanted = contract(20_000, 3500);
        ports[0] = PortDemand {
            active: Some(wanted),
            demand: DemandState::Satisfied(wanted),
            ..marked
        };
        assert_eq!(
            shares(pool, INPUT_MV, ports)[0],
            contract(20_000, 3510).cost_mw()
        );

        // A second port splits the pool equally, whatever the cables.
        ports[0] = marked;
        ports[1] = sink();
        assert_eq!(shares(pool, INPUT_MV, ports)[..2], [pool / 2; 2]);
        // A larger pool leaves the 3 A port at its limit and gives the rest to the 5 A cable.
        let large = most + standard + 5000;
        assert_eq!(shares(large, INPUT_MV, ports)[..2], [most, standard]);
        // A 5 A cable changes nothing on a 9 V input.
        assert_eq!(
            shares(pool, LOW_INPUT_MV, [marked; 5]),
            shares(pool, LOW_INPUT_MV, [sink(); 5])
        );
        // A limit still caps the port.
        ports[0].limit_mw = Some(standard);
        assert_eq!(shares(large, INPUT_MV, ports)[0], standard);
        // A share carried over from a 5 A cable can't exceed what the next cable carries.
        ports[0] = PortDemand {
            priority_mw: most,
            limit_mw: Some(most),
            ..sink()
        };
        assert_eq!(shares(large, INPUT_MV, ports)[0], standard);
    }

    #[test]
    fn a_port_that_has_not_answered_gets_what_its_peers_cannot_use() {
        let pool = power_budget_mw(INPUT_MV, 94, false);
        let low = Contract::USB_DEFAULT;
        let peer = |milliamps, demand| PortDemand {
            active: Some(contract(20_000, milliamps)),
            demand,
            ..sink()
        };
        // A slow sink alone is still offered the full power of the port.
        let mut ports = [PortDemand::default(); 5];
        ports[2] = silent(Contract::TYPE_C[0]);
        let alone = shares(pool, INPUT_MV, ports)[2];
        assert_eq!(alone, crate::max_port_cost_mw(INPUT_MV, Cable::Standard));

        // Two contracts leave it 0.9 A. Once one moves, the shared
        // minimum comes before further growth at the other port.
        ports[0] = peer(2000, DemandState::AtLimit);
        ports[2] = silent(low);
        for (other, ma) in [
            (peer(2020, DemandState::AtLimit), 900),
            (
                peer(1000, DemandState::Satisfied(contract(20_000, 1000))),
                1500,
            ),
        ] {
            ports[1] = other;
            assert_eq!(start(allocate(pool, INPUT_MV, ports)[2]), Some(ma));
        }

        // What neither can use raises its current. Nothing else changes once it has risen.
        for (milliamps, level) in [(2600, Contract::TYPE_C[1]), (1500, Contract::TYPE_C[0])] {
            ports[0] = peer(
                milliamps,
                DemandState::Satisfied(contract(20_000, milliamps)),
            );
            ports[2] = silent(low);
            let grants = allocate(pool, INPUT_MV, ports);
            assert_eq!(start(grants[2]), Some(level.limit_ma));
            ports[2] = silent(level);
            assert_eq!(allocate(pool, INPUT_MV, ports), grants);
        }

        // Two of them split it.
        ports[1] = silent(low);
        ports[2] = silent(low);
        let held = ports[0].held_mw();
        let enough = held + 2 * Contract::TYPE_C[1].cost_mw();
        for (pool, milliamps) in [(enough - 1, 900), (enough, 1500)] {
            let levels = allocate(pool, INPUT_MV, ports).map(start);
            assert_eq!(levels[1..3], [Some(milliamps); 2]);
        }

        ports[0] = PortDemand::default();
        let enough = 2 * Contract::TYPE_C[1].cost_mw();
        for (pool, milliamps) in [(enough - 1, 900), (enough, 1500)] {
            let levels = allocate(pool, INPUT_MV, ports).map(start);
            assert_eq!(levels[1..3], [Some(milliamps); 2]);
        }
    }

    #[test]
    fn a_sink_that_was_reset_restarts_on_its_share_and_not_its_old_contract() {
        let pool = power_budget_mw(INPUT_MV, 94, false);
        let mut ports = [PortDemand {
            active: Some(contract(20_000, 850)),
            demand: DemandState::AtLimit,
            ..sink()
        }; 5];
        ports[4] = PortDemand {
            active: Some(contract(5000, 2550)),
            ..sink()
        };
        assert_eq!(start(allocate(pool, INPUT_MV, ports)[4]), Some(3000));
    }

    #[test]
    fn a_withdrawn_port_releases_its_budget_when_its_switch_opens() {
        let high = Contract::TYPE_C[0];
        let mut ports = [PortDemand::default(); 5];
        ports[0] = PortDemand {
            attached: false,
            ..silent(high)
        };
        ports[1] = sink();
        let pool = 2 * high.cost_mw() + 3 * Contract::USB_DEFAULT.cost_mw() - 1;
        assert_eq!(start(allocate(pool, INPUT_MV, ports)[1]), Some(3000));

        // It also takes none of what's spare.
        let mut beside = ports;
        beside[1] = silent(high);
        assert_eq!(shares(pool, INPUT_MV, beside)[1], pool - high.cost_mw());

        // A newcomer still can't use its power until its switch opens.
        let large = contract(20_000, 3000);
        ports[0].active = Some(large);
        ports[0].demand = DemandState::AtLimit;
        let pool = large.cost_mw() + Contract::TYPE_C[1].cost_mw();
        assert_eq!(start(allocate(pool, INPUT_MV, ports)[1]), Some(1500));
        ports[0] = PortDemand::default();
        assert_eq!(start(allocate(pool, INPUT_MV, ports)[1]), Some(3000));
    }

    #[test]
    fn an_underpowered_sink_can_renegotiate_a_share_from_a_peer_at_its_limit() {
        let large = contract(20_000, 3000);
        // The pool leaves the newcomer the recorded 20 V / 340 mA.
        let pool = large.cost_mw() + contract(5000, 1360).cost_mw();
        let mut ports = [PortDemand::default(); 5];
        ports[0] = sink();
        ports[0].active = Some(large);
        ports[0].demand = DemandState::AtLimit;
        ports[1] = sink();
        let initial = shares(pool, INPUT_MV, ports);
        assert_eq!(initial, [pool / 2, pool - large.cost_mw(), 0, 0, 0]);
        let kept = [large.cost_mw(), pool - large.cost_mw(), 0, 0, 0];

        // An M5 joining an M3 at 20 V / 3 A requested 20 V / 340 mA with Capability
        // Mismatch.
        let offers = crate::fixed_offers(initial[1], INPUT_MV, false, Cable::Standard);
        let rdo = 0x4700_8822;
        let mut demand = SinkDemand::default();
        // A mismatch alone can occur while the selected rail still has headroom.
        demand.accept(&offers, FixedVariableSupply(0x4700_8421));
        assert_eq!(demand.state(), DemandState::AtLimit);
        demand.accept(&offers, FixedVariableSupply(rdo));
        assert_eq!(demand.state(), DemandState::AtLimit);
        let accepted = crate::fixed_contract(&offers, FixedVariableSupply(rdo)).unwrap();
        assert_eq!(accepted, contract(20_000, 340));
        ports[1].active = Some(accepted);
        ports[1].demand = demand.state();
        let cut = shares(pool, INPUT_MV, ports);
        assert_eq!(cut, [pool / 2, initial[1], 0, 0, 0]);

        ports[0].reservation = Reservation::Continuous;
        assert_eq!(shares(pool, INPUT_MV, ports), kept);
        ports[0].reservation = Reservation::Offers;
        ports[0].demand = DemandState::Satisfied(large);
        assert_eq!(shares(pool, INPUT_MV, ports), cut);
        ports[0].demand = DemandState::AtLimit;
        let lower = contract(15_000, 2000);
        ports[0].pending = Some(lower);
        assert_eq!(shares(pool, INPUT_MV, ports), cut);
        ports[0].active = Some(lower);
        ports[0].pending = None;
        assert!(shares(pool, INPUT_MV, ports)[1] >= pool / 2);
    }

    #[test]
    fn a_powered_port_holds_its_usb_allowance_on_a_smaller_contract() {
        let start = Contract::USB_DEFAULT.cost_mw();
        let mut port = sink();
        assert_eq!(port.reserved_mw(false), 0);
        assert_eq!((port.held_mw(), port.reserved_mw(true)), (0, start));
        for milliamps in [0, 100, 900] {
            port.active = Some(contract(5000, milliamps));
            assert_eq!((port.held_mw(), port.reserved_mw(true)), (start, start));
            port.reservation = Reservation::Continuous;
            assert_eq!(port.held_mw(), start);
            port.reservation = Reservation::Offers;
        }
        // The allowance stays reserved until the port's switch opens.
        port.attached = false;
        assert_eq!(port.reserved_mw(true), start);
        port.active = None;
        assert_eq!(port.reserved_mw(true), 0);
    }

    #[test]
    fn an_offer_in_flight_is_funded_without_changing_reported_allocation() {
        let current = contract(5000, 1500);
        let offer = contract(20_000, 420).cost_mw();
        let budget = current.cost_mw() + Contract::USB_DEFAULT.cost_mw();
        let mut ports = [PortDemand::default(); 5];
        ports[0] = silent(current);
        ports[1] = sink();

        ports[0].offering_mw = offer;
        assert_eq!(ports[0].held_mw(), offer);
        assert_eq!(ports[0].reserved_mw(true), current.cost_mw());
        assert_eq!(allocate(budget, INPUT_MV, ports)[1], Grant::Waiting);

        ports[0].advertised_mw = offer;
        ports[0].offering_mw = 0;
        assert_eq!(ports[0].reserved_mw(true), offer);
        assert_eq!(allocate(budget, INPUT_MV, ports)[1], Grant::Waiting);
        ports[0].advertised_mw = 0;
        assert!(matches!(
            allocate(budget, INPUT_MV, ports)[1],
            Grant::External { .. }
        ));
    }

    #[test]
    fn a_protected_port_drawing_less_than_the_usb_default_keeps_power_when_the_pool_shrinks() {
        let start = Contract::USB_DEFAULT.cost_mw();
        let peer = contract(20_000, 1000);
        let mut ports = [PortDemand::default(); 5];
        ports[0] = PortDemand {
            active: Some(contract(5000, 500)),
            demand: DemandState::AtLimit,
            reservation: Reservation::Continuous,
            ..sink()
        };
        ports[1] = PortDemand {
            active: Some(peer),
            demand: DemandState::AtLimit,
            ..sink()
        };
        let fits = peer.cost_mw() + start;
        for pool in [fits, fits - 1] {
            let grants = allocate(pool, INPUT_MV, ports);
            assert!(
                matches!(grants[0], Grant::External { mw, .. } if mw >= start),
                "{pool} mW: {grants:?}"
            );
        }
        // Too small for both, the pool keeps the protected contract.
        assert_eq!(allocate(fits - 1, INPUT_MV, ports)[1], Grant::Off);
    }

    #[test]
    fn a_port_awaiting_isolation_does_not_displace_an_attached_one_when_the_pool_shrinks() {
        let leaving = contract(5000, 3000);
        let staying = contract(20_000, 1000);
        let mut ports = [PortDemand::default(); 5];
        ports[0] = PortDemand {
            active: Some(leaving),
            ..Default::default()
        };
        ports[1] = PortDemand {
            active: Some(staying),
            demand: DemandState::AtLimit,
            ..sink()
        };
        assert!(leaving.cost_mw() < staying.cost_mw());
        let pool = staying.cost_mw() + 1000;
        // Nothing more is granted until the leaving port's switch opens.
        assert_eq!(
            shares(pool, INPUT_MV, ports),
            [0, staying.cost_mw(), 0, 0, 0]
        );
        ports[0].active = None;
        assert_eq!(shares(pool, INPUT_MV, ports), [0, pool, 0, 0, 0]);
    }

    #[test]
    fn a_sink_that_asks_for_less_keeps_a_smaller_share_until_it_takes_more() {
        // An iPad 9 asked for 5 V / 2.55 A from 3 A beside four Macs. Its offer was cut to
        // 2.55 A, it asked for the same again, and it was given 3 A back.
        let pool = power_budget_mw(INPUT_MV, 94, false);
        let mac = PortDemand {
            active: Some(contract(20_000, 850)),
            demand: DemandState::AtLimit,
            ..sink()
        };
        let mut ports = [mac; 5];
        ports[4] = sink();
        let mut demand = SinkDemand::default();
        let mut ask = |ports: &mut [PortDemand; 5], rdo: u32| {
            let grants = shares(pool, INPUT_MV, *ports);
            let offers = crate::fixed_offers(grants[4], INPUT_MV, false, Cable::Standard);
            let request = FixedVariableSupply(rdo);
            demand.accept(&offers, request);
            ports[4].active = Some(crate::fixed_contract(&offers, request).unwrap());
            ports[4].advertised_mw = offers.cost_mw();
            ports[4].demand = demand.state();
            (offers.raw().map(|pdo| (pdo & 0x3ff) * 10), demand.state())
        };
        let same = 0x1203_fcff; // PDO 1, 2.55 A, maximum 2.55 A
        let satisfied = DemandState::Satisfied(contract(5000, 2550));
        assert_eq!(ask(&mut ports, same), ([3000, 1850, 1110, 830], satisfied));
        let (kept, state) = ask(&mut ports, same);
        assert_eq!(state, satisfied);
        assert!((2560..2600).contains(&kept[0]), "{kept:?}");
        assert_eq!(ask(&mut ports, same), (kept, satisfied));
        let smaller = shares(pool, INPUT_MV, ports);
        assert!(smaller[4] < pool / 5 && smaller[0] > pool / 5);

        // Running iPadOS, it took all of the 15 V offer.
        let ma = kept[2] / 10;
        let (_, state) = ask(&mut ports, (3 << 28) | (ma << 10) | ma);
        assert_ne!(state, satisfied);
        assert_eq!(shares(pool, INPUT_MV, ports)[4], pool / 5);

        // It dips back to 5 V before each new contract. That can't cut its share again.
        ask(&mut ports, same);
        assert_eq!(shares(pool, INPUT_MV, ports)[4], pool / 5);
    }

    #[test]
    fn a_sink_taking_3_a_after_zero_keeps_its_funded_offer() {
        let pool = power_budget_mw(INPUT_MV, 94, false);
        let mut ports = [sink(); 5];
        let offers = crate::fixed_offers(pool / 5, INPUT_MV, false, Cable::Standard);
        let mut demand = SinkDemand::default();
        for rdo in [0x1300_0000, 0x1304_b12c] {
            let request = FixedVariableSupply(rdo);
            demand.accept(&offers, request);
            ports[0].active = Some(crate::fixed_contract(&offers, request).unwrap());
            ports[0].advertised_mw = offers.cost_mw();
            ports[0].demand = demand.state();
        }
        let next = crate::fixed_offers(
            shares(pool, INPUT_MV, ports)[0],
            INPUT_MV,
            false,
            Cable::Standard,
        );
        assert_eq!(next.raw(), offers.raw());
        let lower = FixedVariableSupply((2 << 28) | (150 << 10) | 150);
        demand.accept(&next, lower);
        assert_eq!(demand.state(), DemandState::Satisfied(contract(9000, 1500)));
    }

    #[test]
    fn a_sink_asleep_at_5_v_keeps_the_share_it_asked_for_awake() {
        // A MacBook Neo beside an M5 Air on a 96 W supply. Awake, it asked for 15 V / 2.33 A
        // from 2.79 A. Asleep, it asked for 5 V / 3 A, and once with Capability Mismatch
        // after a new offer.
        let pool = power_budget_mw(INPUT_MV, 94, false);
        let mut ports = [PortDemand::default(); 5];
        ports[0] = PortDemand {
            active: Some(contract(20_000, 2120)),
            demand: DemandState::AtLimit,
            ..sink()
        };
        ports[1] = sink();
        let mut demand = SinkDemand::default();
        let mut ask = |ports: &mut [PortDemand; 5], rdo: u32| {
            let offers = crate::fixed_offers(
                shares(pool, INPUT_MV, *ports)[1],
                INPUT_MV,
                false,
                Cable::Standard,
            );
            let request = FixedVariableSupply(rdo);
            demand.accept(&offers, request);
            ports[1].active = Some(crate::fixed_contract(&offers, request).unwrap());
            ports[1].advertised_mw = offers.cost_mw();
            ports[1].demand = demand.state();
            offers.raw().map(|pdo| (pdo & 0x3ff) * 10)
        };
        let (awake, asleep, mismatch) = (0x3303_a4e9, 0x1304_b12c, 0x1704_b12c);
        assert_eq!(ask(&mut ports, awake), [3000, 3000, 2790, 2090]);
        let wanted = DemandState::Satisfied(contract(15_000, 2330));
        assert_eq!(ports[1].demand, wanted);
        let kept = ask(&mut ports, asleep);
        assert_eq!(kept[..3], [3000, 3000, 2340]);
        for rdo in [awake, asleep, mismatch, asleep, awake] {
            assert_eq!(ask(&mut ports, rdo), kept);
            assert_eq!(ports[1].demand, wanted);
        }
        // Its peer has the rest.
        let held = crate::source::holding_mw(contract(15_000, 2330), INPUT_MV, Cable::Standard);
        assert_eq!(shares(pool, INPUT_MV, ports), [pool - held, held, 0, 0, 0]);

        // Taking the step above what it asked for asks for more.
        ask(&mut ports, (3 << 28) | (234 << 10) | 234);
        assert_eq!(ports[1].demand, DemandState::AtLimit);
        // The first request of a sink that attaches asleep says nothing of what it wants.
        let mut demand = SinkDemand::default();
        let offers = crate::fixed_offers(pool / 2, INPUT_MV, false, Cable::Standard);
        demand.accept(&offers, FixedVariableSupply(asleep));
        assert_eq!(demand.state(), DemandState::Resting(contract(5000, 3000)));
    }

    #[test]
    fn a_first_offer_stays_funded_until_the_reply_or_failed_transmission() {
        let pool = 60_000;
        let mut ports = [PortDemand::default(); 5];
        ports[0] = sink();
        ports[1] = sink();
        let offered = shares(pool, INPUT_MV, ports)[1];
        ports[1].advertised_mw = offered;
        ports[1].active = Some(Contract::USB_DEFAULT);
        assert_eq!(ports[1].reserved_mw(true), offered);
        assert_eq!(ports[1].held_mw(), offered);
        ports[0].active = Some(contract(20_000, 1400));
        ports[0].demand = DemandState::AtLimit;
        ports[2] = sink();
        // Lowering a grant cannot recall the unanswered offer on the wire.
        let asked = shares(pool, INPUT_MV, ports);
        assert!(asked[1] < offered);
        assert!(asked[0].max(ports[0].held_mw()) + offered + asked[2] <= pool);
        ports[1].advertised_mw = 0;
        ports[1].demand = DemandState::Silent;
        assert_eq!(
            shares(pool, INPUT_MV, ports)[1],
            Contract::SHARED_MIN.cost_mw()
        );
        let requested = contract(20_000, 780);
        ports[1].pending = Some(requested);
        assert_eq!(ports[1].reserved_mw(true), requested.cost_mw());
        ports[1].active = ports[1].pending.take();
        ports[1].pending = Some(Contract::USB_DEFAULT);
        assert_eq!(ports[1].reserved_mw(true), requested.cost_mw());
    }

    #[test]
    fn simultaneous_pd_attachments_settle_on_a_weak_input() {
        let pool = power_budget_mw(LOW_INPUT_MV, 60, false);
        let share = pool / 3;
        for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0]] {
            let mut ports = [PortDemand::default(); 5];
            ports[..3].fill(sink());
            let mut sinks = [SinkDemand::default(); 3];
            for port in &mut ports[..3] {
                port.advertised_mw = share;
            }
            let mut offers = [crate::fixed_offers(share, LOW_INPUT_MV, false, Cable::Standard); 3];
            let level = contract(9000, offers[0].get(2).unwrap().raw_max_current() * 10);
            let mut settled = false;
            for _ in 0..12 {
                for i in order {
                    let grants = shares(pool, LOW_INPUT_MV, ports);
                    let offer = offers[i].raw()[1] & 0x3ff;
                    let rdo = (2 << 28) | (offer << 10) | offer;
                    let request =
                        crate::fixed_contract(&offers[i], FixedVariableSupply(rdo)).unwrap();
                    if ports[i].advertised_mw > 0 {
                        assert!(request.permitted(grants[i], LOW_INPUT_MV));
                        ports[i].advertised_mw = 0;
                    }
                    if request.permitted(grants[i], LOW_INPUT_MV) {
                        sinks[i].accept(&offers[i], FixedVariableSupply(rdo));
                        ports[i].active = Some(request);
                        ports[i].demand = sinks[i].state();
                    }
                    offers[i] =
                        crate::fixed_offers(grants[i], LOW_INPUT_MV, false, Cable::Standard);
                }
                if ports[..3].iter().all(|p| p.active == Some(level))
                    && shares(pool, LOW_INPUT_MV, ports) == [share, share, share, 0, 0]
                {
                    settled = true;
                    break;
                }
            }
            assert!(settled, "attachment order {order:?}");
        }
    }

    #[test]
    fn three_macs_at_their_wire_limits_keep_stable_offers_on_a_9v_supply() {
        let pool = power_budget_mw(LOW_INPUT_MV, 60, false);
        let share = pool / 3;
        let offers = crate::fixed_offers(share, LOW_INPUT_MV, false, Cable::Standard);
        assert_eq!(offers.raw().map(|p| (p & 0x3ff) * 10), [1390, 770, 0, 0]);
        let limit = |position: u8| u32::from(offers.get(position).unwrap().raw_max_current());
        let mut ports = [PortDemand::default(); 5];
        let mut demand = [SinkDemand::default(); 3];
        ports[..3].fill(PortDemand {
            active: Some(contract(9000, limit(2) as u16 * 10)),
            demand: DemandState::AtLimit,
            ..sink()
        });
        // The 3 Macs alternate rails and change the mismatch bit. Each keeps requesting the
        // selected rail's limit, some with a 3 A maximum. The requests follow a recorded
        // exchange with each current set to the offer.
        for (i, position, mismatch, three_amps) in [
            (0, 2, false, false),
            (1, 2, false, false),
            (2, 2, false, false),
            (0, 1, true, true),
            (1, 2, true, false),
            (2, 2, true, true),
            (0, 2, false, false),
            (1, 1, true, false),
            (2, 1, true, true),
            (1, 2, false, false),
            (2, 2, false, false),
        ] {
            let maximum = if three_amps { 300 } else { limit(position) };
            let rdo = FixedVariableSupply(
                (u32::from(position) << 28)
                    | (u32::from(mismatch) << 26)
                    | (3 << 24)
                    | (limit(position) << 10)
                    | maximum,
            );
            demand[i].accept(&offers, rdo);
            ports[i].active = Some(crate::fixed_contract(&offers, rdo).unwrap());
            ports[i].demand = demand[i].state();
            assert_eq!(
                shares(pool, LOW_INPUT_MV, ports),
                [share, share, share, 0, 0]
            );
        }
        assert!(demand.iter().all(|d| d.state() == DemandState::AtLimit));
    }

    #[test]
    fn accepted_reductions_cover_only_the_starts_they_can_fund() {
        let old = contract(5000, 1970);
        let reduced = contract(5000, 1500);
        let peer = PortDemand {
            active: Some(old),
            advertised_mw: reduced.cost_mw(),
            demand: DemandState::AtLimit,
            ..sink()
        };
        let mut ports = [peer, peer, peer, sink(), sink()];
        let budget = 3 * old.cost_mw();
        let waiting = |ports| {
            let grants = allocate(budget, INPUT_MV, ports);
            [grants[3], grants[4]]
        };

        // A lower advertisement alone can't release a contract. One reduction
        // saves 2.66 W, short of the 4.72 W needed to start a port.
        assert_eq!(waiting(ports), [Grant::Waiting; 2]);
        ports[0].pending = Some(reduced);
        assert_eq!(waiting(ports), [Grant::Waiting; 2]);
        ports[1].pending = Some(reduced);
        assert_eq!(waiting(ports), [Grant::Settling, Grant::Waiting]);
        assert_eq!(ports[0].held_mw(), old.cost_mw());

        ports[1].offering_mw = old.cost_mw();
        assert_eq!(waiting(ports), [Grant::Waiting; 2]);
        ports[1].offering_mw = 0;
        ports[1].pending = None;
        assert_eq!(waiting(ports), [Grant::Waiting; 2]);

        ports[0].active = ports[0].pending.take();
        ports[1].active = Some(reduced);
        ports[2].pending = Some(reduced);
        let [first, second] = waiting(ports);
        assert!(matches!(first, Grant::External { .. }));
        assert_eq!(second, Grant::Waiting);
    }

    #[test]
    fn a_joining_sink_waits_until_a_peer_at_its_limit_has_moved_to_the_level() {
        let old = contract(20_000, 2500);
        let reduced = contract(20_000, 2400);
        let peer = contract(20_000, 900);
        let floor = Contract::USB_DEFAULT.cost_mw();
        let pool = reduced.cost_mw() + peer.cost_mw() + floor;
        let mut ports = [PortDemand::default(); 5];
        ports[0] = sink();
        ports[0].active = Some(old);
        ports[0].demand = DemandState::AtLimit;
        ports[1] = sink();
        ports[1].active = Some(peer);
        ports[1].demand = DemandState::Satisfied(peer);
        ports[2] = sink();

        let kept = crate::source::holding_mw(peer, INPUT_MV, Cable::Standard);
        let level = (pool - kept) / 2;
        let asked = [level, kept, 0, 0, 0];
        assert_eq!(shares(pool, INPUT_MV, ports), asked);
        assert_eq!(allocate(pool, INPUT_MV, ports)[2], Grant::Waiting);
        ports[0].pending = Some(reduced);
        assert_eq!(shares(pool, INPUT_MV, ports), asked);
        assert_eq!(allocate(pool, INPUT_MV, ports)[2], Grant::Settling);
        ports[0].active = Some(reduced);
        ports[0].pending = Some(old);
        assert_eq!(shares(pool, INPUT_MV, ports), asked);
        ports[0].pending = None;
        assert_eq!(
            shares(pool, INPUT_MV, ports),
            [level, peer.cost_mw(), floor, 0, 0]
        );
        ports[0].active = Some(contract(20_000, 1300));
        assert_eq!(shares(pool, INPUT_MV, ports), [level, kept, level, 0, 0]);
    }

    #[test]
    fn weak_sources_admit_as_many_starting_floors_as_fit() {
        let floor = Contract::USB_DEFAULT.cost_mw();
        let mut ports = [sink(); 5];
        ports[4].active = Some(Contract::USB_DEFAULT);
        for count in 0..=5 {
            let admitted = shares(count * floor, INPUT_MV, ports);
            assert_eq!(
                admitted.iter().filter(|&&mw| mw >= floor).count(),
                count as usize
            );
            assert_eq!(admitted[4], if count == 0 { 0 } else { floor });
            if count > 0 {
                assert_eq!(
                    shares(count * floor - 1, INPUT_MV, ports)
                        .into_iter()
                        .filter(|&mw| mw > 0)
                        .count(),
                    count as usize - 1
                );
            }
        }
    }

    #[test]
    fn a_new_sink_waits_instead_of_reducing_a_protected_contract() {
        let mut ports = [sink(); 5];
        let live = contract(20_000, 2000);
        ports[4].active = Some(live);
        ports[4].demand = DemandState::AtLimit;
        ports[4].reservation = Reservation::Continuous;
        let floor = Contract::USB_DEFAULT.cost_mw();
        let pool = live.cost_mw() + 3 * floor;
        assert_eq!(
            shares(pool, INPUT_MV, ports),
            [floor, floor, floor, 0, live.cost_mw()]
        );
        ports[4].reservation = Reservation::Offers;
        assert_eq!(
            shares(pool, INPUT_MV, ports),
            [floor, floor, floor, 0, pool / 5]
        );

        ports[4].reservation = Reservation::Continuous;
        ports[0].active = Some(live);
        assert_eq!(
            shares(live.cost_mw(), INPUT_MV, ports),
            [0, 0, 0, 0, live.cost_mw()]
        );
    }

    #[test]
    fn a_protected_contract_survives_a_budget_cut_below_the_advertised_power() {
        let protected = contract(20_000, 1500);
        let peer = contract(20_000, 1000);
        let offers = crate::fixed_offers(45_000, INPUT_MV, false, Cable::Standard);
        let mut ports = [PortDemand::default(); 5];
        ports[0] = PortDemand {
            active: Some(protected),
            advertised_mw: offers.cost_mw(),
            demand: DemandState::Satisfied(protected),
            reservation: Reservation::Continuous,
            ..sink()
        };
        ports[1] = PortDemand {
            active: Some(peer),
            advertised_mw: advertised(peer.cost_mw()),
            demand: DemandState::AtLimit,
            ..sink()
        };
        assert!(offers.cost_mw() > protected.cost_mw());
        let pool = (protected.cost_mw() + offers.cost_mw()) / 2;
        assert!(pool < offers.cost_mw() && pool < protected.cost_mw() + peer.cost_mw());
        let grants = allocate(pool, INPUT_MV, ports);
        let Grant::External { mw: granted, .. } = grants[0] else {
            panic!("protected withdrawn: {grants:?}");
        };
        assert!(granted >= protected.cost_mw() && granted < offers.cost_mw());
        assert_eq!(grants[1], Grant::Off);
        // An unfunded request from the old offer list gets Reject. That preserves the
        // existing contract.
        let funding = crate::Funding::External {
            budget_mw: granted.max(ports[0].held_mw()),
            input_mv: INPUT_MV,
        };
        let ma = u32::from(offers.get(4).unwrap().raw_max_current());
        let top = FixedVariableSupply((4 << 28) | (ma << 10) | ma);
        assert_eq!(
            crate::evaluate(&offers, top, funding, Some(20_000)),
            Err(crate::Refusal::Unfunded)
        );
        let again = FixedVariableSupply((4 << 28) | (150 << 10) | 150);
        assert_eq!(
            crate::evaluate(&offers, again, funding, Some(20_000)),
            Ok(protected)
        );
    }

    #[test]
    fn a_sink_changing_rails_at_the_same_funding_is_sent_nothing_new() {
        // 2 Airs and an ESP. The ESP never answers PD. The second Air alternates between the
        // 20 V limit and 5 V / 3 A, as in a recorded exchange.
        let pool = power_budget_mw(INPUT_MV, 94, false);
        let starting = Contract::SHARED_MIN.cost_mw();
        let level = (pool - starting) / 2;
        let offers = crate::fixed_offers(level, INPUT_MV, false, Cable::Standard);
        assert_eq!(
            offers.raw().map(|p| (p & 0x3ff) * 10),
            [3000, 3000, 2540, 1900]
        );
        let mut ports = [PortDemand::default(); 5];
        for i in [0, 1] {
            ports[i] = PortDemand {
                active: Some(contract(20_000, 1900)),
                advertised_mw: offers.cost_mw(),
                demand: DemandState::AtLimit,
                ..sink()
            };
        }
        ports[2] = PortDemand {
            active: Some(Contract::SHARED_MIN),
            demand: DemandState::Silent,
            ..sink()
        };
        assert_eq!(shares(pool, INPUT_MV, ports)[..2], [level; 2]);
        let mut demand = SinkDemand::default();
        for _ in 0..3 {
            for (position, ma) in [(1, 300), (4, 190)] {
                let rdo = FixedVariableSupply((position << 28) | (ma << 10) | ma);
                demand.accept(&offers, rdo);
                ports[1].active = Some(crate::fixed_contract(&offers, rdo).unwrap());
                ports[1].demand = demand.state();
                let grant = shares(pool, INPUT_MV, ports)[1];
                assert_eq!(
                    crate::fixed_offers(grant, INPUT_MV, false, Cable::Standard),
                    offers
                );
            }
        }
    }

    #[test]
    fn a_protected_port_with_a_small_offer_leaves_the_rest_to_its_peers() {
        let pool = power_budget_mw(INPUT_MV, 94, false);
        let starting = Contract::USB_DEFAULT.cost_mw();
        let kept = crate::fixed_offers(starting, INPUT_MV, false, Cable::Standard);
        let mut ports = [PortDemand::default(); 5];
        ports[0] = PortDemand {
            active: Some(contract(5000, 900)),
            advertised_mw: kept.cost_mw(),
            demand: DemandState::AtLimit,
            reservation: Reservation::Continuous,
            ..sink()
        };
        let level = (pool - starting) / 2;
        ports[1] = PortDemand {
            active: Some(contract(20_000, 2010)),
            advertised_mw: advertised(level),
            demand: DemandState::AtLimit,
            ..sink()
        };
        let grants = shares(pool, INPUT_MV, ports);
        assert_eq!(grants[0], kept.cost_mw().max(starting));
        assert_eq!(
            grants[1],
            crate::max_port_cost_mw(INPUT_MV, Cable::Standard).min(pool - grants[0])
        );
        assert!(grants[1] > level);
    }

    #[test]
    fn simultaneous_requests_cannot_exceed_room_left_by_other_committed_or_pending_ports() {
        let contracts = [
            None,
            Some(Contract::USB_DEFAULT),
            Some(contract(5000, 2000)),
            Some(contract(15_000, 1800)),
            Some(contract(5000, 0)),
        ];
        for mask in 0..32 {
            for phase in 0..5 {
                let ports = core::array::from_fn(|i| PortDemand {
                    attached: mask & (1 << i) != 0,
                    active: contracts[(phase + i) % 5],
                    pending: if i == 2 { contracts[4 - phase] } else { None },
                    advertised_mw: 0,
                    offering_mw: 0,
                    demand: [
                        DemandState::Unknown,
                        DemandState::Satisfied(contract(9000, 2000)),
                        DemandState::AtLimit,
                        DemandState::Silent,
                    ][(phase + i) % 4],
                    reservation: if i == 4 {
                        Reservation::Continuous
                    } else {
                        Reservation::Offers
                    },
                    cable: if i == 3 {
                        Cable::FiveAmp
                    } else {
                        Cable::Standard
                    },
                    requested_mw: 0,
                    priority_mw: if i == phase {
                        crate::offer_budget_mw(INPUT_MV, 30)
                    } else {
                        0
                    },
                    limit_mw: (i == 1).then_some(crate::offer_budget_mw(INPUT_MV, 10)),
                });
                let automatic = ports.map(|port| PortDemand {
                    priority_mw: 0,
                    limit_mw: None,
                    ..port
                });
                let mut supplies = ports;
                for (port, output) in supplies[2..4]
                    .iter_mut()
                    .zip([contract(12_000, 1000), contract(20_000, 2000)])
                {
                    port.demand = DemandState::Unknown;
                    port.reservation = Reservation::Supply(output.cost_mw());
                }
                let mut requesting = supplies;
                requesting[2].requested_mw = 20_000;
                requesting[0].requested_mw = 5_000;
                for ports in [automatic, ports, supplies, requesting] {
                    let held = ports.map(PortDemand::held_mw);
                    for pool in (0..=90_000).step_by(1301) {
                        let grants = shares(pool, INPUT_MV, ports);
                        let mut retained = 0;
                        let mut before_isolation = 0;
                        for i in 0..5 {
                            let cost = grants[i].max(held[i]);
                            before_isolation += cost;
                            if grants[i] > 0 {
                                assert!(ports[i].attached);
                                assert!(Contract::USB_DEFAULT.permitted(grants[i], INPUT_MV));
                                retained += cost;
                            }
                        }
                        assert!(retained <= pool);
                        assert!(before_isolation <= pool.max(held.iter().sum()));
                    }
                }
            }
        }
    }

    #[test]
    fn a_larger_supply_only_needs_room_for_the_difference() {
        let mut ports = [PortDemand::default(); 5];
        ports[0] = sink().into_supply(true, 5_000);
        ports[1] = sink();
        ports[2] = sink();
        ports[2].reservation = Reservation::Continuous;
        ports[2].active = Some(Contract::SHARED_MIN);
        let protected = ports[2].held_mw();
        ports[0].requested_mw = 8_000;
        let pool = 30_000 + protected;
        assert_eq!(shares(pool, INPUT_MV, ports)[0], 5_000);
        assert_eq!(
            shares(pool, INPUT_MV, ports)[1..3].iter().sum::<u32>(),
            pool - 8_000
        );
        ports[0].requested_mw = pool;
        let plan = shares(pool, INPUT_MV, ports);
        assert_eq!(plan[0], 5_000);
        assert_eq!(plan[1], Contract::USB_DEFAULT.cost_mw());
        assert_eq!(plan[2], protected);
    }

    #[test]
    fn a_manual_output_books_exactly_its_setpoint_without_a_usb_floor() {
        let mut ports = [PortDemand::default(); 5];
        for ma in [50, 100, 500, 900, 4000] {
            let output = Contract::direct(5000, ma);
            let cost = output.cost_mw();
            ports[0] = PortDemand {
                reservation: Reservation::Supply(cost),
                ..sink()
            };
            for active in [None, Some(output)] {
                ports[0].active = active;
                assert_eq!(ports[0].reserved_mw(true), cost);
                assert_eq!(shares(cost, INPUT_MV, ports)[0], cost);
                assert_eq!(allocate(cost - 1, INPUT_MV, ports)[0], Grant::Off);
            }
        }
        // A live decrease must hold the higher cost until the stage has been programmed.
        let smaller = Contract::direct(5000, 100);
        assert_eq!(smaller.cost_mw(), 502);
        ports[0].reservation = Reservation::Supply(smaller.cost_mw());
        ports[1] = sink();
        let previous = ports[0].active.unwrap().cost_mw();
        assert_eq!(shares(previous, INPUT_MV, ports), [502, 0, 0, 0, 0]);
        ports[0].active = Some(smaller);
        assert!(shares(previous, INPUT_MV, ports)[1] > 0);
    }

    #[test]
    fn switching_to_a_supply_retains_only_enforceable_usb_commitments() {
        let budget = power_budget_mw(INPUT_MV, 60, false);
        let active = Contract::usb(5000, 3000);
        let pending = Contract::usb(9000, 2500);
        let cost = Contract::direct(5000, 500).cost_mw();
        let mut ports = [PortDemand::default(); 5];
        ports[1] = PortDemand {
            active: Some(active),
            ..sink()
        };
        let offered = PortDemand {
            active: Some(active),
            advertised_mw: 54_124,
            offering_mw: 54_000,
            ..sink()
        };
        assert_eq!(
            offered.into_supply(true, cost).held_mw(),
            offered.advertised_mw
        );
        for reservation in [Reservation::Contract, Reservation::Continuous] {
            let held = PortDemand {
                reservation,
                ..offered
            };
            ports[0] = held.into_supply(true, cost);
            assert_eq!(ports[0].held_mw(), active.cost_mw());
            let plan = allocate(budget, INPUT_MV, ports);
            assert!(matches!(plan[1], Grant::External { mw, .. } if mw >= active.cost_mw()));
            let changing = PortDemand {
                pending: Some(pending),
                ..held
            };
            assert_eq!(
                changing.into_supply(true, cost).held_mw(),
                pending.cost_mw()
            );
        }
    }

    #[test]
    fn a_stale_offer_hold_does_not_displace_continuous_work() {
        let mut ports = [PortDemand::default(); 5];
        ports[0] = PortDemand {
            active: Some(Contract::USB_DEFAULT),
            reservation: Reservation::Contract,
            ..sink()
        };
        let large = contract(5000, 3000);
        ports[1] = PortDemand {
            active: Some(large),
            reservation: Reservation::Continuous,
            ..sink()
        };
        assert_eq!(shares(20_759, INPUT_MV, ports)[..2], [0, large.cost_mw()]);
        ports[1] = PortDemand {
            active: Some(large),
            reservation: Reservation::Supply(large.cost_mw()),
            ..sink()
        };
        assert_eq!(shares(20_759, INPUT_MV, ports)[..2], [0, large.cost_mw()]);
    }

    #[test]
    fn allocations_reserve_logic_and_side_power() {
        let input_mw = u32::from(INPUT_MV) * 94 * 50 / 1000;
        let budget = power_budget_mw(INPUT_MV, 94, false);
        // The board and UI draw 3 W before conversion and cable losses.
        assert!(budget + 3000 < input_mw);
        assert_eq!(power_budget_mw(INPUT_MV, 94, true), budget - 35_000);
        assert_eq!(power_budget_mw(LOW_INPUT_MV, 60, true), 0);
    }
}
