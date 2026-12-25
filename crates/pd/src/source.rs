//! Fixed USB PD source offers and request validation. See Linux's
//! [tcpm_pd_check_request](https://github.com/torvalds/linux/blob/master/drivers/usb/typec/tcpm/tcpm.c)
//! for the fixed-request current and Capability Mismatch rules.

use heapless::Vec;
use usbpd::protocol_layer::message::data::{
    request::FixedVariableSupply,
    source_capabilities::{FixedSupply, PowerDataObject, SourceCapabilities},
};

use crate::cable::Cable;

const RAILS_MV: [u16; 4] = [5000, 9000, 15_000, 20_000];

/// Model the stage and output path loss as a series resistance.
const PATH_MOHM: u64 = 160;

/// Converter setpoint for a nominal rail. 5 V is set 100 mV high for the drop to the
/// connector.
pub const fn setpoint_mv(mv: u16) -> u16 {
    if mv == 5000 { 5100 } else { mv }
}

/// Write a voltage without rounding or trailing zeros.
pub fn write_voltage(out: &mut impl core::fmt::Write, mv: u16) -> core::fmt::Result {
    write_thousandths(out, mv.into(), "V")
}

/// Write an operating current without rounding or trailing zeros.
pub fn write_current(out: &mut impl core::fmt::Write, ma: u16) -> core::fmt::Result {
    if (1..1000).contains(&ma) {
        return write!(out, "{ma}mA");
    }
    write_thousandths(out, ma.into(), "A")
}

/// Write a power without rounding or trailing zeros.
pub fn write_power(out: &mut impl core::fmt::Write, mw: u32) -> core::fmt::Result {
    write_thousandths(out, mw, "W")
}

fn write_thousandths(out: &mut impl core::fmt::Write, value: u32, unit: &str) -> core::fmt::Result {
    let whole = value / 1000;
    match value % 1000 {
        0 => write!(out, "{whole}{unit}"),
        n if n.is_multiple_of(100) => write!(out, "{whole}.{}{unit}", n / 100),
        n if n.is_multiple_of(10) => write!(out, "{whole}.{:02}{unit}", n / 10),
        n => write!(out, "{whole}.{n:03}{unit}"),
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
    /// Default Type-C current. A powered port needs at least this to start.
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

    pub(crate) fn nominal_mw(self) -> u32 {
        u32::from(self.millivolts) * u32::from(self.limit_ma) / 1000
    }

    /// The converter can make this voltage from the input, within the budget.
    pub fn funded(self, budget_mw: u32, input_mv: u16) -> bool {
        supports_voltage(self.millivolts, input_mv) && self.cost_mw() <= budget_mw
    }

    pub fn permitted(self, budget_mw: u32, input_mv: u16) -> bool {
        self.funded(budget_mw, input_mv)
            && self.limit_ma <= Cable::FiveAmp.limit_ma(self.millivolts)
    }
}

fn supports_voltage(mv: u16, input_mv: u16) -> bool {
    match mv {
        ..=9000 => input_mv >= 7000,
        // A live falling transition returns energy to the input in forced PWM.
        9001..=20_000 => input_mv >= 14_250,
        _ => false,
    }
}

/// Shared budget that funds the port's largest profile on this input.
pub fn max_port_cost_mw(input_mv: u16, cable: Cable) -> u32 {
    highest_rail(input_mv).map_or(0, |millivolts| {
        let ma = cable.limit_ma(millivolts);
        Contract {
            millivolts,
            operating_ma: ma,
            limit_ma: ma,
        }
        .cost_mw()
    })
}

/// Fund the target at any supported voltage, including conversion losses.
/// Allocation also applies the attached cable's ceiling.
pub fn offer_budget_mw(input_mv: u16, watts: u8) -> u32 {
    fixed_offers(u32::MAX, input_mv, false, Cable::FiveAmp)
        .limited_to(watts)
        .cost_mw()
}

fn highest_rail(input_mv: u16) -> Option<u16> {
    RAILS_MV
        .into_iter()
        .rev()
        .find(|&mv| supports_voltage(mv, input_mv))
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
    /// A connector limit applies to every advertised voltage, independent of
    /// the conversion losses that the input budget must also cover.
    pub fn limited_to(mut self, watts: u8) -> Self {
        for supply in self.0.iter_mut().flatten() {
            // PDO units are 50 mV and 10 mA.
            let steps = u32::from(watts) * 2000 / u32::from(supply.raw_voltage());
            *supply =
                supply.with_raw_max_current(steps.min(u32::from(supply.raw_max_current())) as u16);
        }
        self
    }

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

    /// Whether the offers cover the contract with no more to spare than [`holding_mw`] leaves.
    pub(crate) fn only_hold(&self, contract: Contract) -> bool {
        let floor = contract.cost_mw().max(Contract::USB_DEFAULT.cost_mw());
        self.cost_mw() < floor + HOLDING_SPARE_MW
            && self.iter().any(|supply| {
                supply.raw_voltage() * 50 == contract.millivolts
                    && supply.raw_max_current() * 10 >= contract.limit_ma
            })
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

/// Largest 10 mA step on the rail, up to the cable's limit, whose contract the budget funds.
fn funded_ma(mv: u16, budget_mw: u32, cable: Cable) -> u16 {
    let funded = |steps: u16| {
        let ma = steps * 10;
        let contract = Contract {
            millivolts: mv,
            operating_ma: ma,
            limit_ma: ma,
        };
        contract.cost_mw() <= budget_mw
    };
    let (mut low, mut high) = (0_u16, cable.limit_ma(mv) / 10);
    if funded(high) {
        return high * 10;
    }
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
pub fn fixed_offers(budget_mw: u32, input_mv: u16, unconstrained: bool, cable: Cable) -> Offers {
    if !Contract::USB_DEFAULT.permitted(budget_mw, input_mv) {
        return Offers::default();
    }
    let supported = |mv: u16| supports_voltage(mv, input_mv);
    let Some(highest) = highest_rail(input_mv) else {
        return Offers::default();
    };
    let ceiling_mw = u32::from(highest) / 1000 * u32::from(funded_ma(highest, budget_mw, cable));
    let mut offers = Offers::default();
    for (i, mv) in RAILS_MV.into_iter().enumerate() {
        if !supported(mv) {
            break;
        }
        let mut ma = funded_ma(mv, budget_mw, cable);
        if mv != highest && ceiling_mw > 0 {
            let below = (ceiling_mw - 1) / (u32::from(mv) / 1000) / 10 * 10;
            ma = ma.min(below as u16);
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

/// The most [`holding_mw`] adds to a contract, over every rail and current.
const HOLDING_SPARE_MW: u32 = 500;

/// Leave one 10 mA step above the contract when the rail permits it. A sink at
/// its limit can request more. Lower rails also have to stay below the highest
/// rail's advertised power.
pub(crate) fn holding_mw(contract: Contract, input_mv: u16, cable: Cable) -> u32 {
    let limit = cable.limit_ma(contract.millivolts);
    let wanted = (u32::from(contract.limit_ma) + 10).min(limit.into());
    let holds = |budget_mw| {
        fixed_offers(budget_mw, input_mv, false, cable)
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
    External { budget_mw: u32, input_mv: u16 },
}

impl Funding {
    pub fn covers(self, contract: Contract) -> bool {
        match self {
            Self::Host => contract.millivolts == 5000 && contract.limit_ma == 0,
            Self::External {
                budget_mw,
                input_mv,
            } => contract.permitted(budget_mw, input_mv),
        }
    }
}

/// Keep the last advertisement while the protected contract is funded. A
/// request from that list still has to fit the current budget.
pub fn advertisement(
    available: Offers,
    advertised: Offers,
    protected: Option<Contract>,
    funding: Funding,
) -> Offers {
    match protected {
        Some(held) if !advertised.is_empty() && funding.covers(held) => advertised,
        _ => available,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    Invalid(RequestError),
    Unfunded,
    /// The port must stay at its current voltage.
    VoltageLocked,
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
            Self::VoltageLocked => "the port must stay at its current voltage",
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
        return Err(Refusal::VoltageLocked);
    }
    Ok(contract)
}

/// The 5 V / 0 mA offer allows PD signalling on host power.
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
    fn only_the_first_offer_declares_usb_data_and_the_supplys_power_flag() {
        let offers = fixed_offers(u32::MAX, 20_000, true, Cable::Standard).raw();
        assert_eq!(offers[0], 0x0c01_912c);
        assert!(offers[1..].iter().all(|&raw| raw >> 20 == 0));
        assert_eq!(
            fixed_offers(u32::MAX, 20_000, false, Cable::Standard).raw()[0],
            0x0401_912c
        );
        assert_eq!(host_offers().raw(), [0x0401_9000, 0, 0, 0]);
        assert_eq!(host_offers().capabilities().pdos().len(), 1);
        assert_eq!(
            fixed_offers(u32::MAX, 20_000, true, Cable::Standard)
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
        assert_eq!(contract(5000, 3000).cost_mw(), 16_740);
        assert_eq!(contract(20_000, 3000).cost_mw(), 61_440);
        assert_eq!(contract(20_000, 850).cost_mw(), 17_116);
        assert_eq!(Contract::USB_DEFAULT.cost_mw(), 4720);
        assert_eq!(max_port_cost_mw(INPUT_MV, Cable::Standard), 61_440);
        assert_eq!(max_port_cost_mw(LOW_INPUT_MV, Cable::Standard), 28_440);
        assert_eq!(max_port_cost_mw(5000, Cable::Standard), 0);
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
                    let offers = fixed_offers(budget, input_mv, false, Cable::Standard);
                    let ma = offers.get(1).unwrap().raw_max_current() * 10;
                    assert!(ma >= held.limit_ma, "{input_mv} mV, {budget} mW: {ma} mA");
                }
            }
        }
    }

    #[test]
    fn offers_need_the_usb_floor_and_an_input_above_each_rail() {
        let floor = Contract::USB_DEFAULT.cost_mw();
        assert_eq!(
            amps(fixed_offers(floor, INPUT_MV, false, Cable::Standard))[0],
            900
        );
        assert_eq!(
            fixed_offers(floor - 1, INPUT_MV, false, Cable::Standard),
            Offers::default()
        );
        assert_eq!(
            fixed_offers(63_000, 5000, false, Cable::Standard),
            Offers::default()
        );
        // A 9 V input offers 5 and 9 V only.
        let low = amps(fixed_offers(6030, LOW_INPUT_MV, false, Cable::Standard));
        assert!(low[0] > 0 && low[1] > 0 && low[2..] == [0, 0], "{low:?}");
        assert_eq!(
            amps(fixed_offers(u32::MAX, INPUT_MV, false, Cable::Standard)),
            [3000; 4]
        );
    }

    #[test]
    fn every_offer_is_funded_and_the_highest_rail_offers_the_most_watts() {
        let watts = |supply: FixedSupply| {
            u32::from(supply.raw_voltage()) * 50 * u32::from(supply.raw_max_current()) * 10
        };
        for cable in [Cable::Standard, Cable::FiveAmp] {
            let most = max_port_cost_mw(INPUT_MV, cable);
            for budget in Contract::USB_DEFAULT.cost_mw()..=most + 1000 {
                let objects = fixed_offers(budget, INPUT_MV, false, cable);
                let top = objects.get(4).unwrap();
                for (i, mv) in RAILS_MV.into_iter().enumerate() {
                    let supply = objects.get(i as u8 + 1).unwrap();
                    let ma = u32::from(supply.raw_max_current()) * 10;
                    let limit = u32::from(cable.limit_ma(mv));
                    assert!(ma <= limit);
                    let rdo = request(i as u32 + 1, ma, ma);
                    let selected = fixed_contract(&objects, rdo).unwrap();
                    assert!(selected.permitted(budget, INPUT_MV));
                    // Another 10 mA is past the cable's limit, unfunded or level with the top
                    // rail.
                    let unfunded = contract(mv, ma as u16 + 10).cost_mw() > budget;
                    if mv == 20_000 {
                        assert!(ma == limit || unfunded);
                    } else {
                        assert!(watts(supply) < watts(top));
                        assert!(ma == limit || unfunded || (ma + 10) * u32::from(mv) >= watts(top));
                    }
                }
            }
        }
    }

    #[test]
    fn only_a_five_amp_cable_raises_the_20_v_offer() {
        let amps = |input_mv, cable| amps(fixed_offers(u32::MAX, input_mv, false, cable));
        assert_eq!(amps(INPUT_MV, Cable::FiveAmp), [3000, 3000, 3000, 4000]);
        assert_eq!(amps(LOW_INPUT_MV, Cable::FiveAmp), [3000, 3000, 0, 0]);
        assert_eq!(max_port_cost_mw(INPUT_MV, Cable::FiveAmp), 82_560);
        assert_eq!(
            max_port_cost_mw(LOW_INPUT_MV, Cable::FiveAmp),
            max_port_cost_mw(LOW_INPUT_MV, Cable::Standard)
        );
        // An unidentified cable keeps 3 A however large the budget.
        let funded = max_port_cost_mw(INPUT_MV, Cable::FiveAmp);
        assert_eq!(amps(INPUT_MV, Cable::default()), [3000; 4]);
        assert_eq!(
            fixed_offers(funded, INPUT_MV, false, Cable::Standard),
            fixed_offers(u32::MAX, INPUT_MV, false, Cable::Standard)
        );
        assert!(contract(20_000, 4000).permitted(funded, INPUT_MV));
        assert!(!contract(20_000, 4010).permitted(u32::MAX, INPUT_MV));
        assert!(!contract(15_000, 3010).permitted(u32::MAX, INPUT_MV));
        // A request can't reach past the list its cable was offered.
        let standard = fixed_offers(u32::MAX, INPUT_MV, false, Cable::Standard);
        assert_eq!(
            fixed_contract(&standard, request(4, 4000, 4000)),
            Err(RequestError::OperatingCurrentExceeded)
        );
    }

    #[test]
    fn a_funded_protected_contract_keeps_its_advertisement() {
        let external = |budget_mw| Funding::External {
            budget_mw,
            input_mv: INPUT_MV,
        };
        let offered = fixed_offers(
            max_port_cost_mw(INPUT_MV, Cable::Standard),
            INPUT_MV,
            true,
            Cable::Standard,
        );
        let held = contract(20_000, 1500);
        // A smaller budget still covers the active contract even though the old
        // advertisement includes unfunded 3 A offers.
        let shrunk = fixed_offers(held.cost_mw(), INPUT_MV, true, Cable::Standard);
        assert_eq!(
            advertisement(shrunk, offered, Some(held), external(held.cost_mw())),
            offered
        );
        let full = fixed_offers(u32::MAX, INPUT_MV, true, Cable::Standard);
        assert_eq!(
            advertisement(full, offered, Some(held), external(u32::MAX)),
            offered
        );
        let less = held.cost_mw() - 1;
        let lower = fixed_offers(less, INPUT_MV, true, Cable::Standard);
        assert_eq!(
            advertisement(lower, offered, Some(held), external(less)),
            lower
        );
        assert_eq!(
            advertisement(shrunk, offered, None, external(held.cost_mw())),
            shrunk
        );
        assert_eq!(
            advertisement(full, Offers::default(), Some(held), external(u32::MAX)),
            full
        );
        let low_input = Funding::External {
            budget_mw: u32::MAX,
            input_mv: LOW_INPUT_MV,
        };
        let nine = fixed_offers(u32::MAX, LOW_INPUT_MV, true, Cable::Standard);
        assert_eq!(advertisement(nine, offered, Some(held), low_input), nine);
    }

    #[test]
    fn a_request_against_an_earlier_advertisement_is_judged_by_the_present_funding() {
        let offered = fixed_offers(
            max_port_cost_mw(INPUT_MV, Cable::Standard),
            INPUT_MV,
            false,
            Cable::Standard,
        );
        let held = contract(20_000, 1500);
        let funding = Funding::External {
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
            Err(Refusal::VoltageLocked)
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
    fn the_holding_budget_offers_one_step_more_than_the_contract() {
        for cable in [Cable::Standard, Cable::FiveAmp] {
            for (i, mv) in RAILS_MV.into_iter().enumerate() {
                let offered = |budget_mw| {
                    let supply = fixed_offers(budget_mw, INPUT_MV, false, cable).get(i as u8 + 1);
                    supply.map_or(0, |supply| supply.raw_max_current() * 10)
                };
                let limit = cable.limit_ma(mv);
                for ma in (0..=limit).step_by(10) {
                    let held = contract(mv, ma);
                    let floor = held.cost_mw().max(Contract::USB_DEFAULT.cost_mw());
                    let step = (ma + 10).min(limit);
                    let holding = holding_mw(held, INPUT_MV, cable);
                    assert!(offered(holding) >= step);
                    assert!(offered(holding - 1) < step || holding == floor);
                    if mv == 20_000 {
                        assert_eq!(holding, contract(mv, step).cost_mw().max(floor));
                    }
                    assert!(
                        holding - floor < HOLDING_SPARE_MW,
                        "{mv} mV {ma} mA: {holding} for {floor}"
                    );
                }
            }
        }
    }

    #[test]
    fn requests_for_absent_offers_are_rejected() {
        let low_input = fixed_offers(25_000, LOW_INPUT_MV, false, Cable::Standard);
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
        let pdos = fixed_offers(
            contract(20_000, 1500).cost_mw(),
            20_000,
            false,
            Cable::Standard,
        );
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
        let pdos = fixed_offers(u32::MAX, 20_000, false, Cable::Standard);
        let flags = (1 << 25) | (1 << 24) | (1 << 23) | (1 << 22);
        let flagged = FixedVariableSupply(request(2, 2000, 2000).0 | flags);
        assert!(fixed_contract(&pdos, flagged).is_ok());
    }
}
