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

/// What to reserve for a port. A manual supply programs the requested
/// voltage directly. A USB contract can compensate for the path drop.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Contract {
    pub millivolts: u16,
    pub operating_ma: u16,
    pub limit_ma: u16,
    reference_mv: u16,
}

impl Contract {
    /// What a sink can draw without PD at each Type-C current, highest first.
    pub const TYPE_C: [Self; 3] = [Self::usb(5000, 3000), Self::SHARED_MIN, Self::USB_DEFAULT];
    /// Per-port minimum capability for shared charging (USB Type-C 2.5, §4.8.6.1).
    pub const SHARED_MIN: Self = Self::usb(5000, 1500);
    /// Managed admission can start here or wait when the supply, an explicit limit
    /// or protected work prevents shared charging at 1.5 A.
    pub const USB_DEFAULT: Self = Self::usb(5000, 900);

    pub const fn usb(millivolts: u16, milliamps: u16) -> Self {
        Self {
            reference_mv: setpoint_mv(millivolts),
            ..Self::direct(millivolts, milliamps)
        }
    }

    pub const fn direct(millivolts: u16, milliamps: u16) -> Self {
        Self {
            millivolts,
            operating_ma: milliamps,
            limit_ma: milliamps,
            reference_mv: millivolts,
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
        let output_uw = u64::from(self.reference_mv) * ma;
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
    RAILS_MV
        .into_iter()
        .rev()
        .find(|&mv| supports_voltage(mv, input_mv))
        .map_or(0, |mv| Contract::usb(mv, cable.limit_ma(mv)).cost_mw())
}

/// Bus cost of the largest PD rating up to the target, including conversion losses.
/// Allocation also applies the attached cable's ceiling.
pub fn offer_budget_mw(input_mv: u16, watts: u8) -> u32 {
    fixed_offers(u32::MAX, input_mv, false, Cable::FiveAmp)
        .limited_to(watts)
        .cost_mw()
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
    pub fn limited_to(self, watts: u8) -> Self {
        self.rated(u32::from(watts) * 1000)
    }

    /// PD 2.0 Table 10-2 and §10.2.3. Each required rail supplies 3 A until
    /// one supplies the port's rating. Its actual 10 mA step caps every
    /// optional rail, even if a higher voltage would cost less to produce.
    pub(crate) fn rated(mut self, limit_mw: u32) -> Self {
        let mut rating_mw = None;
        for supply in self.0.iter_mut().flatten() {
            let step_mw = u32::from(supply.raw_voltage()) / 2; // 50 mV × 10 mA
            let steps =
                (rating_mw.unwrap_or(limit_mw) / step_mw).min(u32::from(supply.raw_max_current()));
            *supply = supply.with_raw_max_current(steps as u16);
            if steps < 300 || steps * step_mw == limit_mw {
                rating_mw.get_or_insert(steps * step_mw);
            }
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
                Contract::usb(supply.raw_voltage() * 50, supply.raw_max_current() * 10).cost_mw()
            })
            .max()
            .unwrap_or(0)
    }

    /// Whether the offers cover the contract with no more to spare than [`holding_mw`] leaves.
    pub(crate) fn only_hold(&self, contract: Contract) -> bool {
        // The advertised currents already include the attached cable's limit.
        self.cost_mw() <= holding_cost_mw(contract, Cable::FiveAmp)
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
    let funded = |steps: u16| Contract::usb(mv, steps * 10).cost_mw() <= budget_mw;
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

/// Offer every supported voltage up to the largest PD rating the port can fund.
pub fn fixed_offers(budget_mw: u32, input_mv: u16, unconstrained: bool, cable: Cable) -> Offers {
    if !Contract::USB_DEFAULT.permitted(budget_mw, input_mv) {
        return Offers::default();
    }
    let mut offers = Offers::default();
    for (i, mv) in RAILS_MV.into_iter().enumerate() {
        if !supports_voltage(mv, input_mv) {
            break;
        }
        offers.0[i] = Some(fixed(mv, funded_ma(mv, budget_mw, cable)));
    }
    offers.0[0] = offers.0[0].map(|first| {
        first
            .with_unconstrained_power(unconstrained)
            .with_usb_communications_capable(true)
    });
    offers.rated(u32::MAX)
}

/// Leave a 10 mA step above the contract so a satisfied sink can ask for more.
pub(crate) fn holding_mw(contract: Contract, input_mv: u16, cable: Cable) -> u32 {
    if !supports_voltage(contract.millivolts, input_mv)
        || contract.limit_ma > cable.limit_ma(contract.millivolts)
    {
        return contract.cost_mw().max(Contract::USB_DEFAULT.cost_mw());
    }
    holding_cost_mw(contract, cable)
}

/// Round up on the required rail to cover the requested power on any rail.
/// A lower rail at 3 A can be the most expensive part of the offer.
fn holding_cost_mw(contract: Contract, cable: Cable) -> u32 {
    let ma = (contract.limit_ma + 10).min(cable.limit_ma(contract.millivolts));
    let wanted_mw = Contract::usb(contract.millivolts, ma).nominal_mw();
    let mut cost = Contract::USB_DEFAULT.cost_mw();
    for mv in RAILS_MV {
        let ma = wanted_mw.div_ceil(u32::from(mv) / 100) * 10;
        let required = Contract::usb(mv, ma.min(u32::from(cable.limit_ma(mv))) as u16);
        cost = cost.max(required.cost_mw());
        if required.nominal_mw() >= wanted_mw {
            break;
        }
    }
    cost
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
        operating_ma,
        ..Contract::usb(offer.raw_voltage() * 50, maximum_ma.min(offered_ma))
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
        Contract::usb(millivolts, milliamps)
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
            fixed_offers(63_000, 6999, false, Cable::Standard),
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
    fn optional_rails_cannot_exceed_the_port_rating() {
        // An iPad's 5 V / 2.79 A request left a 2.80 A offer. Even though
        // the same budget funds 770 mA at 20 V, this port is rated for 14 W.
        let ipad = fixed_offers(15_536, INPUT_MV, false, Cable::Standard);
        assert_eq!(amps(ipad), [2800, 1550, 930, 700]);
        let full = fixed_offers(u32::MAX, INPUT_MV, false, Cable::FiveAmp);
        // At Limit 20 W, 9 V / 2.22 A sets the rating at 19.98 W.
        assert_eq!(amps(full.limited_to(20)), [3000, 2220, 1330, 990]);
        assert_eq!(amps(full.limited_to(15)), [3000, 1660, 1000, 750]);
        assert_eq!(amps(full.limited_to(27)), [3000, 3000, 1800, 1350]);
        assert_eq!(amps(full.limited_to(45)), [3000, 3000, 3000, 2250]);
    }

    fn check_rating(offers: Offers, input: u16, cable: Cable, budget: u32, limit_mw: u32) {
        let currents = amps(offers);
        let volts = [5, 9, 15, 20];
        let rating = volts
            .into_iter()
            .zip(currents)
            .map(|(v, ma)| v * ma)
            .max()
            .unwrap();
        assert!(rating <= limit_mw);
        // PD 2.0 Table 10-2. The required rail must actually deliver the PDP.
        let required = match rating {
            ..=15_000 => 0,
            15_001..=27_000 => 1,
            27_001..=45_000 => 2,
            _ => 3,
        };
        assert_eq!(volts[required] * currents[required], rating);
        let count = if input < 14_250 { 2 } else { 4 };
        assert_eq!(offers.iter().count(), count);
        for (i, v) in volts.into_iter().take(count).enumerate() {
            let mv = (v * 1000) as u16;
            let ma = currents[i];
            let rdo = request(i as u32 + 1, ma, ma);
            let selected = fixed_contract(&offers, rdo).unwrap();
            assert_eq!(selected, contract(mv, ma as u16));
            assert!(selected.permitted(budget, input));
            let limit = u32::from(cable.limit_ma(mv));
            assert_eq!(ma, (rating / v / 10 * 10).min(limit));
            // At 3 A the next step belongs to the next voltage.
            if (i == 0 || currents[i - 1] == 3000) && ma < limit && (ma + 10) * v <= limit_mw {
                assert!(contract(mv, ma as u16 + 10).cost_mw() > budget);
            }
        }
    }

    #[test]
    fn every_budget_and_limit_funds_one_rating_across_all_offers() {
        for (input, cable) in [
            (7000, Cable::Standard),
            (14_249, Cable::FiveAmp),
            (14_250, Cable::Standard),
            (INPUT_MV, Cable::FiveAmp),
        ] {
            let mut previous = Offers::default();
            for budget in Contract::USB_DEFAULT.cost_mw()..=86_457 {
                let offers = fixed_offers(budget, input, false, cable);
                check_rating(offers, input, cable, budget, u32::MAX);
                if offers != previous {
                    assert!(offers.cost_mw() > previous.cost_mw());
                    for watts in 5..=80 {
                        check_rating(
                            offers.limited_to(watts),
                            input,
                            cable,
                            budget,
                            u32::from(watts) * 1000,
                        );
                    }
                    previous = offers;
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
        // The active 1.50 A contract still fits, but offering it again would
        // also require 15 V / 2 A, which costs more.
        assert_eq!(amps(shrunk), [3000, 3000, 1980, 1480]);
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
                    let offers = fixed_offers(holding, INPUT_MV, false, cable);
                    assert!(offers.only_hold(held));
                    assert_eq!(offers.cost_mw(), holding);
                }
            }
        }
    }

    #[test]
    fn a_spare_step_across_the_15_w_boundary_still_settles() {
        use crate::power::{DemandState, SinkDemand};

        // A 20 V sink asks for 740 mA when it has room, but takes the full
        // offer when cut back. Even 750 mA needs the full 5 V / 3 A rail.
        let wanted = contract(20_000, 740);
        let budget = holding_mw(wanted, INPUT_MV, Cable::Standard);
        assert_eq!(budget, 16_740);
        let reduced = fixed_offers(budget, INPUT_MV, false, Cable::Standard);
        assert_eq!(amps(reduced), [3000, 1800, 1080, 810]);
        let full = fixed_offers(u32::MAX, INPUT_MV, false, Cable::Standard);
        assert!(!full.only_hold(wanted));
        let mut demand = SinkDemand::default();
        for expected in [DemandState::AtLimit, DemandState::Satisfied(wanted)] {
            demand.accept(&full, request(4, 740, 740));
            demand.accept(&reduced, request(4, 810, 810));
            assert_eq!(demand.state(), expected);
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
            offer_budget_mw(INPUT_MV, 30),
            INPUT_MV,
            false,
            Cable::Standard,
        );
        assert_eq!(amps(pdos), [3000, 3000, 2000, 1500]);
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
