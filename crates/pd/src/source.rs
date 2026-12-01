//! Fixed USB PD source offers and request validation. See Linux's
//! [tcpm_pd_check_request](https://github.com/torvalds/linux/blob/master/drivers/usb/typec/tcpm/tcpm.c)
//! for the fixed-request current and Capability Mismatch rules.

use heapless::Vec;
use usbpd::protocol_layer::message::data::{
    request::FixedVariableSupply,
    source_capabilities::{FixedSupply, PowerDataObject, SourceCapabilities},
};

const RAILS_MV: [u16; 4] = [5000, 9000, 15_000, 20_000];

/// Loss between the bus and the connector as a series resistance. The bench measured about
/// I² × 0.16 Ω through the stage and output path on every rail.
const PATH_MOHM: u64 = 160;

/// Converter setpoint for a nominal rail. 5 V is set 100 mV high for the drop to the
/// connector.
pub const fn setpoint_mv(mv: u16) -> u16 {
    if mv == 5000 { 5100 } else { mv }
}

/// Write an operating current without rounding or trailing zeros.
pub fn write_current(out: &mut impl core::fmt::Write, ma: u16) -> core::fmt::Result {
    if (1..1000).contains(&ma) {
        return write!(out, "{ma}mA");
    }
    let amps = ma / 1000;
    let fraction = ma % 1000;
    match fraction {
        0 => write!(out, "{amps}A"),
        n if n.is_multiple_of(100) => write!(out, "{amps}.{}A", n / 100),
        n if n.is_multiple_of(10) => write!(out, "{amps}.{:02}A", n / 10),
        n => write!(out, "{amps}.{n:03}A"),
    }
}

/// Capability Mismatch can describe demand above the contract's current limit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Contract {
    pub millivolts: u16,
    pub operating_ma: u16,
    pub limit_ma: u16,
}

impl Contract {
    /// What a sink can draw without PD at each Type-C current, highest first.
    pub const TYPE_C: [Self; 3] = [Self::at_5v(3000), Self::at_5v(1500), Self::USB_DEFAULT];
    /// Default Type-C current. A charging port needs at least this to start.
    pub const USB_DEFAULT: Self = Self::at_5v(900);

    const fn at_5v(milliamps: u16) -> Self {
        Self {
            millivolts: 5000,
            operating_ma: milliamps,
            limit_ma: milliamps,
        }
    }

    /// The highest Type-C current the budget covers, or the default.
    pub fn type_c(budget_mw: u32) -> Self {
        Self::TYPE_C
            .into_iter()
            .find(|contract| contract.cost_mw() <= budget_mw)
            .unwrap_or(Self::USB_DEFAULT)
    }

    /// Bus power the contract can draw: the converter's setpoint at the current limit plus
    /// the stage and output path loss.
    pub fn cost_mw(self) -> u32 {
        let ma = u64::from(self.limit_ma);
        let output_uw = u64::from(setpoint_mv(self.millivolts)) * ma;
        let loss_uw = PATH_MOHM * ma * ma / 1000;
        (output_uw + loss_uw).div_ceil(1000) as u32
    }

    pub fn permitted(self, budget_mw: u32, input_mv: u16) -> bool {
        supports_voltage(self.millivolts, input_mv)
            && self.limit_ma <= 3000
            && self.cost_mw() <= budget_mw
    }
}

fn supports_voltage(mv: u16, input_mv: u16) -> bool {
    match mv {
        5000 | 9000 => input_mv >= 7000,
        // A live falling transition returns energy to the input in forced PWM.
        15_000 | 20_000 => input_mv >= 14_250,
        _ => false,
    }
}

/// Shared budget that funds the port's largest profile on this input.
pub fn max_port_cost_mw(input_mv: u16) -> u32 {
    RAILS_MV
        .into_iter()
        .rev()
        .find(|&mv| supports_voltage(mv, input_mv))
        .map_or(0, |millivolts| {
            Contract {
                millivolts,
                operating_ma: 3000,
                limit_ma: 3000,
            }
            .cost_mw()
        })
}

/// The TPS55288 has a 10 mΩ shunt and 50 mA steps. Leave 250 mA of headroom above the
/// agreed draw.
pub const fn nominal_limit_ma(ma: u16) -> u16 {
    ma.div_ceil(50) * 50 + 250
}

/// Accepted connector voltage for a nominal rail.
pub const fn voltage_window(mv: u16) -> (u16, u16) {
    if mv == 5000 {
        (4850, 5350)
    } else {
        (mv - mv / 20, mv + mv / 20)
    }
}

/// USB PD vSrcValid (§4.1.2.1) allows another 0.5 V during load steps and transitions.
pub const fn valid_window(mv: u16) -> (u16, u16) {
    let (low, high) = voltage_window(mv);
    (low - 500, high + 500)
}

fn fixed(mv: u16, ma: u16) -> FixedSupply {
    FixedSupply(0)
        .with_raw_voltage(mv / 50)
        .with_raw_max_current(ma / 10)
}

/// Fixed PDOs in wire order, starting with 5 V.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Offers([Option<FixedSupply>; 4]);

impl Offers {
    pub fn is_empty(&self) -> bool {
        self.0[0].is_none()
    }

    /// Look up a PDO by its 1-based request position.
    pub fn get(&self, position: u8) -> Option<FixedSupply> {
        usize::from(position)
            .checked_sub(1)
            .and_then(|i| self.0.get(i).copied().flatten())
    }

    pub fn iter(&self) -> impl Iterator<Item = FixedSupply> + '_ {
        self.0.iter().flatten().copied()
    }

    pub fn capabilities(&self) -> SourceCapabilities {
        let mut pdos = Vec::new();
        for supply in self.iter() {
            let _ = pdos.push(PowerDataObject::FixedSupply(supply));
        }
        SourceCapabilities::new_with_pdos(pdos)
    }

    /// Cost of the largest contract the sink can request from this advertisement.
    pub fn cost_mw(&self) -> u32 {
        self.iter()
            .map(|supply| {
                let ma = supply.raw_max_current() * 10;
                Contract {
                    millivolts: supply.raw_voltage() * 50,
                    operating_ma: ma,
                    limit_ma: ma,
                }
                .cost_mw()
            })
            .max()
            .unwrap_or(0)
    }

    /// The objects as the wire carries them, zero padded.
    pub fn raw(&self) -> [u32; 4] {
        self.0.map(|supply| supply.map_or(0, |supply| supply.0))
    }

    /// Treat offers within 1 current step (10 mA) as equal power after rounding.
    pub(crate) fn highest(&self, position: u8) -> bool {
        self.get(position).is_some_and(|chosen| {
            let voltage = u32::from(chosen.raw_voltage());
            let current = u32::from(chosen.raw_max_current());
            self.iter().all(|supply| {
                let power = u32::from(supply.raw_voltage()) * u32::from(supply.raw_max_current());
                power <= voltage * current || (current < 300 && power < voltage * (current + 1))
            })
        })
    }
}

/// Largest 10 mA step on the rail, up to 3 A, whose contract the budget funds.
fn funded_ma(mv: u16, budget_mw: u32) -> u16 {
    let funded = |steps: u16| {
        let ma = steps * 10;
        let contract = Contract {
            millivolts: mv,
            operating_ma: ma,
            limit_ma: ma,
        };
        contract.cost_mw() <= budget_mw
    };
    let (mut low, mut high) = (0_u16, 300);
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        if funded(mid) {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    low * 10
}

/// A port shares one allocation across its supported voltages. Each rail offers the most
/// current the allocation funds. Keep the highest rail's offer strictly above the others in
/// nominal power so rounding cannot move a sink to a lower voltage at the same budget.
pub fn fixed_offers(budget_mw: u32, input_mv: u16, unconstrained: bool) -> Offers {
    if !Contract::USB_DEFAULT.permitted(budget_mw, input_mv) {
        return Offers::default();
    }
    let supported = |mv: u16| supports_voltage(mv, input_mv);
    let Some(highest) = RAILS_MV.into_iter().rev().find(|&mv| supported(mv)) else {
        return Offers::default();
    };
    let ceiling_mw = u32::from(highest) / 1000 * u32::from(funded_ma(highest, budget_mw));
    let mut offers = Offers::default();
    for (i, mv) in RAILS_MV.into_iter().enumerate() {
        if !supported(mv) {
            break;
        }
        let mut ma = funded_ma(mv, budget_mw);
        if mv != highest && ceiling_mw > 0 {
            let below = (ceiling_mw - 1) / (u32::from(mv) / 1000) / 10 * 10;
            ma = ma.min(below.min(3000) as u16);
        }
        offers.0[i] = Some(fixed(mv, ma));
    }
    offers.0[0] = offers.0[0].map(|first| {
        first
            .with_unconstrained_power(unconstrained)
            .with_usb_communications_capable(true)
    });
    offers
}

/// Leave one 10 mA step above the contract when the rail permits it. A sink at
/// its limit can request more. Lower rails also have to stay below the highest
/// rail's advertised power.
pub(crate) fn holding_mw(contract: Contract, input_mv: u16) -> u32 {
    let wanted = (u32::from(contract.limit_ma) + 10).min(3000);
    let holds = |budget_mw| {
        fixed_offers(budget_mw, input_mv, false)
            .iter()
            .any(|supply| {
                u32::from(supply.raw_voltage()) * 50 == u32::from(contract.millivolts)
                    && u32::from(supply.raw_max_current()) * 10 >= wanted
            })
    };
    let mut low = contract.cost_mw().max(Contract::USB_DEFAULT.cost_mw());
    let mut high = low + 1000;
    if !holds(high) {
        return low;
    }
    while low < high {
        let mid = low + (high - low) / 2;
        if holds(mid) {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    low
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Funding {
    Host,
    Brick { budget_mw: u32, input_mv: u16 },
}

impl Funding {
    pub fn covers(self, contract: Contract) -> bool {
        match self {
            Self::Host => contract.millivolts == 5000 && contract.limit_ma == 0,
            Self::Brick {
                budget_mw,
                input_mv,
            } => contract.permitted(budget_mw, input_mv),
        }
    }
}

/// Keep the last advertisement through a restore while the active contract is funded. A
/// request from that list still has to fit the current budget.
pub fn advertisement(
    available: Offers,
    advertised: Offers,
    restoring: Option<Contract>,
    funding: Funding,
) -> Offers {
    match restoring {
        Some(held) if !advertised.is_empty() && funding.covers(held) => advertised,
        _ => available,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    Invalid(RequestError),
    Unfunded,
    /// The requested voltage would interrupt an active restore.
    Restoring,
}

impl Refusal {
    pub fn text(self) -> &'static str {
        match self {
            Self::Invalid(RequestError::ObjectPosition) => "it names a PDO that isn't offered",
            Self::Invalid(RequestError::OperatingCurrentExceeded) => {
                "its operating current is more than the PDO offers"
            }
            Self::Invalid(RequestError::MaximumCurrentExceeded) => {
                "its maximum current is more than the PDO offers"
            }
            Self::Unfunded => "the supply can't cover it",
            Self::Restoring => "it would change the voltage during a restore",
        }
    }
}

/// Decode against the advertised PDOs and check against current funding.
pub fn evaluate(
    advertised: &Offers,
    request: FixedVariableSupply,
    funding: Funding,
    keep_mv: Option<u16>,
) -> Result<Contract, Refusal> {
    let contract = fixed_contract(advertised, request).map_err(Refusal::Invalid)?;
    if !funding.covers(contract) {
        return Err(Refusal::Unfunded);
    }
    if keep_mv.is_some_and(|mv| mv != contract.millivolts) {
        return Err(Refusal::Restoring);
    }
    Ok(contract)
}

/// The 5 V / 0 mA offer allows Apple PD signalling on host power.
pub fn host_offers() -> Offers {
    let mut offers = Offers::default();
    offers.0[0] = Some(fixed(5000, 0).with_usb_communications_capable(true));
    offers
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequestError {
    ObjectPosition,
    OperatingCurrentExceeded,
    MaximumCurrentExceeded,
}

pub fn fixed_contract(
    offers: &Offers,
    request: FixedVariableSupply,
) -> Result<Contract, RequestError> {
    let offer = offers
        .get(request.object_position())
        .ok_or(RequestError::ObjectPosition)?;
    let offered_ma = offer.raw_max_current() * 10;
    let operating_ma = request.raw_operating_current() * 10;
    // Older PD sinks can use the requested maximum. PD 3.2 uses operating current
    // for both fields. Ignore a maximum below operating current.
    let maximum_ma = (request.raw_max_operating_current() * 10).max(operating_ma);
    if operating_ma > offered_ma {
        return Err(RequestError::OperatingCurrentExceeded);
    }
    if maximum_ma > offered_ma && !request.capability_mismatch() {
        return Err(RequestError::MaximumCurrentExceeded);
    }
    Ok(Contract {
        millivolts: offer.raw_voltage() * 50,
        operating_ma,
        limit_ma: maximum_ma.min(offered_ma),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Budget voltage of a 20 V gear.
    const INPUT_MV: u16 = 19_400;
    /// Budget voltage of a 9 V gear.
    const LOW_INPUT_MV: u16 = 8730;

    fn request(position: u32, operating_ma: u32, maximum_ma: u32) -> FixedVariableSupply {
        FixedVariableSupply((position << 28) | ((operating_ma / 10) << 10) | (maximum_ma / 10))
    }

    fn mismatch(request: FixedVariableSupply) -> FixedVariableSupply {
        request.with_capability_mismatch(true)
    }

    fn amps(offers: Offers) -> [u32; 4] {
        offers.raw().map(|pdo| (pdo & 0x3ff) * 10)
    }

    fn contract(millivolts: u16, milliamps: u16) -> Contract {
        Contract {
            millivolts,
            operating_ma: milliamps,
            limit_ma: milliamps,
        }
    }

    #[test]
    fn only_the_first_offer_declares_usb_data_and_the_bricks_power_flag() {
        let offers = fixed_offers(u32::MAX, 20_000, true).raw();
        assert_eq!(offers[0], 0x0c01_912c);
        assert!(offers[1..].iter().all(|&raw| raw >> 20 == 0));
        assert_eq!(fixed_offers(u32::MAX, 20_000, false).raw()[0], 0x0401_912c);
        assert_eq!(host_offers().raw(), [0x0401_9000, 0, 0, 0]);
        assert_eq!(host_offers().capabilities().pdos().len(), 1);
        assert_eq!(
            fixed_offers(u32::MAX, 20_000, true)
                .capabilities()
                .pdos()
                .len(),
            4
        );
    }

    #[test]
    fn host_presence_accepts_only_a_zero_current_request() {
        let objects = host_offers();
        assert!(fixed_contract(&objects, request(1, 10, 10)).is_err());
        let contract = fixed_contract(&objects, mismatch(request(1, 0, 1000))).unwrap();
        assert_eq!((contract.millivolts, contract.limit_ma), (5000, 0));
    }

    #[test]
    fn a_contract_costs_its_setpoint_power_and_the_path_loss() {
        assert_eq!(RAILS_MV.map(setpoint_mv), [5100, 9000, 15_000, 20_000]);
        // The TPS55288 reference is 0.8 V + code × 20 mV.
        assert_eq!(
            RAILS_MV.map(|mv| (setpoint_mv(mv) - 800) / 20),
            [215, 410, 710, 960]
        );
        assert_eq!(contract(5000, 3000).cost_mw(), 16_740);
        assert_eq!(contract(20_000, 3000).cost_mw(), 61_440);
        assert_eq!(contract(20_000, 850).cost_mw(), 17_116);
        assert_eq!(Contract::USB_DEFAULT.cost_mw(), 4720);
        assert_eq!(max_port_cost_mw(INPUT_MV), 61_440);
        assert_eq!(max_port_cost_mw(LOW_INPUT_MV), 28_440);
        assert_eq!(max_port_cost_mw(5000), 0);
    }

    #[test]
    fn a_type_c_current_is_one_the_budget_covers() {
        assert_eq!(
            Contract::TYPE_C.map(Contract::cost_mw),
            [16_740, 8010, 4720]
        );
        for (budget, milliamps) in [
            (u32::MAX, 3000),
            (16_740, 3000),
            (16_739, 1500),
            (8010, 1500),
            (8009, 900),
            (4720, 900),
            (0, 900),
        ] {
            assert_eq!(Contract::type_c(budget), contract(5000, milliamps));
        }
    }

    #[test]
    fn offers_on_a_type_c_current_budget_still_cover_that_current() {
        for input_mv in [INPUT_MV, LOW_INPUT_MV] {
            for held in Contract::TYPE_C {
                for budget in held.cost_mw()..held.cost_mw() + 3000 {
                    let offers = fixed_offers(budget, input_mv, false);
                    let ma = offers.get(1).unwrap().raw_max_current() * 10;
                    assert!(ma >= held.limit_ma, "{input_mv} mV, {budget} mW: {ma} mA");
                }
            }
        }
    }

    #[test]
    fn qualified_rails_share_one_budget_and_lower_rails_lose_more_of_it() {
        // The budget for 20 V 1 A. The other rails carry more current through the same path.
        let shared = fixed_offers(contract(20_000, 1000).cost_mw(), INPUT_MV, false);
        assert_eq!(amps(shared), [3000, 2150, 1320, 1000]);
        // The budget funds 15 V 400 mA, which would tie with 20 V 300 mA.
        assert!(contract(15_000, 400).permitted(6030, INPUT_MV));
        let tied = fixed_offers(6030, INPUT_MV, false);
        assert_eq!(amps(tied), [1140, 660, 390, 300]);
        assert_eq!(
            amps(fixed_offers(6030, LOW_INPUT_MV, false)),
            [1140, 660, 0, 0]
        );
        assert_eq!(fixed_offers(63_000, 5000, false), Offers::default());
        assert_eq!(amps(fixed_offers(u32::MAX, INPUT_MV, false)), [3000; 4]);

        let floor = Contract::USB_DEFAULT.cost_mw();
        assert_eq!(
            amps(fixed_offers(floor, INPUT_MV, false)),
            [900, 510, 300, 230]
        );
        assert_eq!(fixed_offers(floor - 1, INPUT_MV, false), Offers::default());
    }

    #[test]
    fn every_offer_is_funded_and_the_highest_rail_offers_the_most_watts() {
        let watts = |supply: FixedSupply| {
            u32::from(supply.raw_voltage()) * 50 * u32::from(supply.raw_max_current()) * 10
        };
        for budget in Contract::USB_DEFAULT.cost_mw()..=max_port_cost_mw(INPUT_MV) + 1000 {
            let objects = fixed_offers(budget, INPUT_MV, false);
            let top = objects.get(4).unwrap();
            for (i, mv) in RAILS_MV.into_iter().enumerate() {
                let supply = objects.get(i as u8 + 1).unwrap();
                let ma = u32::from(supply.raw_max_current()) * 10;
                let rdo = request(i as u32 + 1, ma, ma);
                let selected = fixed_contract(&objects, rdo).unwrap();
                assert!(selected.permitted(budget, INPUT_MV));
                // Another 10 mA is past the port limit, unfunded or level with the top rail.
                let unfunded = contract(mv, ma as u16 + 10).cost_mw() > budget;
                if mv == 20_000 {
                    assert!(ma == 3000 || unfunded);
                } else {
                    assert!(watts(supply) < watts(top));
                    assert!(ma == 3000 || unfunded || (ma + 10) * u32::from(mv) >= watts(top));
                }
            }
        }
    }

    #[test]
    fn a_restore_keeps_its_advertisement_while_its_contract_is_funded() {
        let brick = |budget_mw| Funding::Brick {
            budget_mw,
            input_mv: INPUT_MV,
        };
        let offered = fixed_offers(max_port_cost_mw(INPUT_MV), INPUT_MV, true);
        let held = contract(20_000, 1500);
        // A smaller budget still covers the active restore contract even though the old
        // advertisement includes unfunded 3 A offers.
        let shrunk = fixed_offers(held.cost_mw(), INPUT_MV, true);
        assert_eq!(
            advertisement(shrunk, offered, Some(held), brick(held.cost_mw())),
            offered
        );
        let full = fixed_offers(u32::MAX, INPUT_MV, true);
        assert_eq!(
            advertisement(full, offered, Some(held), brick(u32::MAX)),
            offered
        );
        let less = held.cost_mw() - 1;
        let lower = fixed_offers(less, INPUT_MV, true);
        assert_eq!(
            advertisement(lower, offered, Some(held), brick(less)),
            lower
        );
        assert_eq!(
            advertisement(shrunk, offered, None, brick(held.cost_mw())),
            shrunk
        );
        assert_eq!(
            advertisement(full, Offers::default(), Some(held), brick(u32::MAX)),
            full
        );
        let low_input = Funding::Brick {
            budget_mw: u32::MAX,
            input_mv: LOW_INPUT_MV,
        };
        let nine = fixed_offers(u32::MAX, LOW_INPUT_MV, true);
        assert_eq!(advertisement(nine, offered, Some(held), low_input), nine);
    }

    #[test]
    fn a_request_against_an_earlier_advertisement_is_judged_by_the_present_funding() {
        let offered = fixed_offers(max_port_cost_mw(INPUT_MV), INPUT_MV, false);
        let held = contract(20_000, 1500);
        let funding = Funding::Brick {
            budget_mw: held.cost_mw(),
            input_mv: INPUT_MV,
        };
        assert_eq!(
            evaluate(&offered, request(4, 1500, 1500), funding, None),
            Ok(held)
        );
        assert_eq!(
            evaluate(&offered, request(4, 3000, 3000), funding, None),
            Err(Refusal::Unfunded)
        );
        assert_eq!(
            evaluate(&offered, request(2, 1000, 1000), funding, Some(20_000)),
            Err(Refusal::Restoring)
        );
        assert_eq!(
            evaluate(&offered, request(4, 1000, 1000), funding, Some(20_000)),
            Ok(contract(20_000, 1000))
        );
        assert_eq!(
            evaluate(&offered, request(5, 0, 0), funding, None),
            Err(Refusal::Invalid(RequestError::ObjectPosition))
        );
        assert_eq!(
            evaluate(&host_offers(), request(1, 0, 0), Funding::Host, None),
            Ok(contract(5000, 0))
        );
        for rdo in [request(1, 0, 10), request(2, 0, 0)] {
            assert_eq!(
                evaluate(&offered, rdo, Funding::Host, None),
                Err(Refusal::Unfunded)
            );
        }
    }

    #[test]
    fn a_connected_sink_sees_capacity_released_by_its_peers() {
        let pool = crate::power::charging_budget_mw(INPUT_MV, 94, false);
        let floor = fixed_offers(Contract::USB_DEFAULT.cost_mw(), INPUT_MV, false);
        let full = fixed_offers(pool, INPUT_MV, false);
        let funding = Funding::Brick {
            budget_mw: pool,
            input_mv: INPUT_MV,
        };
        assert_eq!(advertisement(full, floor, None, funding), full);
    }

    #[test]
    fn the_holding_budget_offers_one_step_more_than_the_contract() {
        for (i, mv) in RAILS_MV.into_iter().enumerate() {
            let offered = |budget_mw| {
                let supply = fixed_offers(budget_mw, INPUT_MV, false).get(i as u8 + 1);
                supply.map_or(0, |supply| supply.raw_max_current() * 10)
            };
            for ma in (0..=3000).step_by(10) {
                let held = contract(mv, ma);
                let floor = held.cost_mw().max(Contract::USB_DEFAULT.cost_mw());
                let step = (ma + 10).min(3000);
                let holding = holding_mw(held, INPUT_MV);
                assert!(offered(holding) >= step);
                assert!(offered(holding - 1) < step || holding == floor);
                if mv == 20_000 {
                    assert_eq!(holding, contract(mv, step).cost_mw().max(floor));
                }
                assert!(
                    holding - floor < 500,
                    "{mv} mV {ma} mA: {holding} for {floor}"
                );
            }
        }
    }

    #[test]
    fn requests_for_absent_offers_are_rejected() {
        let low_input = fixed_offers(25_000, LOW_INPUT_MV, false);
        for position in [0, 3, 4, 7] {
            assert_eq!(
                fixed_contract(&low_input, request(position, 0, 0)),
                Err(RequestError::ObjectPosition)
            );
        }
        assert!(!contract(20_000, 1000).permitted(25_000, LOW_INPUT_MV));
    }

    #[test]
    fn capability_mismatch_reports_demand_without_raising_the_limit() {
        let pdos = fixed_offers(contract(20_000, 1500).cost_mw(), 20_000, false);
        assert_eq!(amps(pdos), [3000, 3000, 1980, 1500]);
        let reported = fixed_contract(&pdos, mismatch(request(4, 1000, 3000))).unwrap();
        assert_eq!((reported.operating_ma, reported.limit_ma), (1000, 1500));
        assert_eq!(
            fixed_contract(&pdos, request(4, 1000, 3000)),
            Err(RequestError::MaximumCurrentExceeded)
        );
        assert_eq!(
            fixed_contract(&pdos, mismatch(request(4, 1510, 1510))),
            Err(RequestError::OperatingCurrentExceeded)
        );
        for maximum_ma in [490, 0] {
            let lower = fixed_contract(&pdos, request(1, 500, maximum_ma)).unwrap();
            assert_eq!((lower.operating_ma, lower.limit_ma), (500, 500));
        }
    }

    #[test]
    fn request_flags_defined_by_later_revisions_do_not_reject_a_request() {
        let pdos = fixed_offers(u32::MAX, 20_000, false);
        let flags = (1 << 25) | (1 << 24) | (1 << 23) | (1 << 22);
        let flagged = FixedVariableSupply(request(2, 2000, 2000).0 | flags);
        assert!(fixed_contract(&pdos, flagged).is_ok());
    }
}
