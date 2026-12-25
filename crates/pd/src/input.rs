//! CH224Q fixed-voltage selection for the power input.

use usbpd::{
    PowerRole,
    protocol_layer::message::{
        data::source_capabilities::{FixedSupply, PowerDataObject, parse_raw_pdo},
        header::{DataMessageType, Header, MessageType},
    },
};

const MAX_OBJECTS: usize = 7;

// CH224Q §5.2.3 defines register 0x0a. A 5 V input cannot turn on the board's bus switch.
const FIXED_MV: [u16; 5] = [5000, 9000, 12_000, 15_000, 20_000];
const SPR_TRANSITION_MS: u64 = 550;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Gear {
    selector: u8,
    pdo_mv: u16,
    current_50ma: u8,
}

/// The millivolts and milliamps a fixed PDO offers.
pub fn fixed_profile(pdo: u32) -> Option<(u16, u16)> {
    match parse_raw_pdo(pdo) {
        PowerDataObject::FixedSupply(supply) => Some(profile(supply)),
        _ => None,
    }
}

fn profile(supply: FixedSupply) -> (u16, u16) {
    (supply.raw_voltage() * 50, supply.raw_max_current() * 10)
}

impl Gear {
    fn from_fixed(supply: FixedSupply) -> Option<Self> {
        let (mv, ma) = profile(supply);
        if !(50..=5000).contains(&ma) {
            return None;
        }
        let selector = FIXED_MV.iter().position(|&v| in_range(v, mv.into()))?;
        Some(Self {
            selector: selector as u8,
            pdo_mv: mv,
            current_50ma: (ma / 50) as u8,
        })
    }

    pub fn nominal_mv(self) -> u16 {
        FIXED_MV[usize::from(self.selector)]
    }

    /// Voltage the gear is budgeted to hold at the input connector at its full current: 3%
    /// under the PDO for the supply's regulation and the cable drop.
    fn input_mv(self) -> u32 {
        u32::from(self.pdo_mv) * 97 / 100
    }

    /// The gear's budget voltage while the bus reads inside its window.
    pub fn budget_mv(self, measured_mv: u32) -> Option<u32> {
        let source = supply_window(self.pdo_mv);
        // The ADC is downstream of the input cable and board. Allow 750 mV cable drop plus
        // the drop across the board's input path.
        let board_drop_mv =
            (u32::from(self.current_50ma) * 50 * crate::power::INPUT_MOHM).div_ceil(1000);
        let low = (source.start() - 750 - board_drop_mv).max(u32::from(MIN_BUS_MV));
        let high = (*source.end()).min(*supply_window(MAX_INPUT_MV).end());
        (low..=high).contains(&measured_mv).then(|| self.input_mv())
    }

    /// The Source must limit its offers to the attached cable (PD §8.6.1.2.2).
    /// CH224Q register 0x50 supplies the current limit of the active gear.
    pub fn current_50ma(self, register: u8) -> Option<u8> {
        (1..=100)
            .contains(&register)
            .then_some(self.current_50ma.min(register))
    }
}

fn in_range(nominal: u16, measured: u32) -> bool {
    let nominal = u32::from(nominal);
    (nominal * 95 / 100..=nominal * 105 / 100).contains(&measured)
}

pub const MAX_INPUT_MV: u16 = 20_000;
/// Lowest protected bus voltage used to qualify an external supply.
pub const MIN_BUS_MV: u16 = 7000;

/// USB PD vSrcNew allows 5% supply tolerance. vSrcValid allows another 0.5 V during a load
/// step. Forced PWM can return energy to an input supply that cannot sink it.
pub fn supply_window(nominal_mv: u16) -> core::ops::RangeInclusive<u32> {
    let nominal = u32::from(nominal_mv);
    nominal * 95 / 100 - 500..=nominal * 105 / 100 + 500
}

pub struct Capabilities {
    pub pdos: [u32; MAX_OBJECTS],
    gears: [Option<Gear>; FIXED_MV.len()],
    /// Unconstrained Power bit in the first fixed PDO.
    pub unconstrained: bool,
}

impl Capabilities {
    /// CH224Q register 0x60 begins with a little-endian Source_Capabilities header.
    pub fn decode(bytes: &[u8; 30]) -> Option<Self> {
        let header = Header::from_bytes(&bytes[..2]).ok()?;
        if header.message_type() != MessageType::Data(DataMessageType::SourceCapabilities)
            || !matches!(header.port_power_role(), PowerRole::Source)
            || header.num_objects() == 0
        {
            return None;
        }
        let mut pdos = [0; MAX_OBJECTS];
        let mut gears = [None; FIXED_MV.len()];
        for (dest, bytes) in pdos[..header.num_objects()]
            .iter_mut()
            .zip(bytes[2..].as_chunks::<4>().0)
        {
            *dest = u32::from_le_bytes(*bytes);
            if let PowerDataObject::FixedSupply(supply) = parse_raw_pdo(*dest)
                && let Some(gear) = Gear::from_fixed(supply)
            {
                // The CH224Q selector specifies voltage only. Duplicate voltages make the
                // current limit ambiguous.
                if gears[usize::from(gear.selector)].replace(gear).is_some() {
                    return None;
                }
            }
        }
        // A source's first object is its 5 V fixed supply.
        let PowerDataObject::FixedSupply(first) = parse_raw_pdo(pdos[0]) else {
            return None;
        };
        (Gear::from_fixed(first)?.selector == 0).then_some(Self {
            pdos,
            gears,
            unconstrained: first.unconstrained_power(),
        })
    }

    /// An open input switch hides the negotiated voltage from the ADC. Budget the shared
    /// presence load against the least capable eligible input.
    pub fn presence_budget_mw(&self, current: u8) -> Option<u32> {
        let mut budget = None;
        for gear in self.gears[1..].iter().flatten() {
            let ma = gear.current_50ma(current)?;
            let mw = crate::power::power_budget_mw(gear.input_mv() as u16, ma, false);
            budget = Some(budget.unwrap_or(u32::MAX).min(mw));
        }
        budget
    }

    pub fn best(&self) -> Option<Gear> {
        self.gears[1..].iter().flatten().copied().max_by_key(|g| {
            (
                u32::from(g.pdo_mv) * u32::from(g.current_50ma),
                g.nominal_mv(),
            )
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Wait,
    Request(u8),
    Confirm(Gear),
}

#[derive(Default)]
pub struct Selection {
    requested_mv: u16,
    issued_ms: Option<u64>,
}

impl Selection {
    pub fn requested_mv(&self) -> u16 {
        self.requested_mv
    }

    pub fn forget_request(&mut self) {
        self.requested_mv = 0;
    }

    pub fn settling(&self, now_ms: u64) -> bool {
        self.issued_ms
            .is_some_and(|t| now_ms - t < SPR_TRANSITION_MS)
    }

    pub fn retry_due(&self, now_ms: u64) -> bool {
        self.issued_ms.is_none_or(|t| now_ms - t >= 1000)
    }

    fn request(&mut self, selector: u8, now_ms: u64, unloaded: bool) -> Action {
        if !unloaded || !self.retry_due(now_ms) {
            return Action::Wait;
        }
        // A failed I²C write may still have reached the CH224Q.
        self.issued_ms = Some(now_ms);
        self.requested_mv = FIXED_MV[usize::from(selector)];
        Action::Request(selector)
    }

    pub fn recover_epr(&mut self, now_ms: u64, unloaded: bool) -> Action {
        self.request(4, now_ms, unloaded)
    }

    pub fn select(
        &mut self,
        caps: &Capabilities,
        measured_mv: Option<u32>,
        now_ms: u64,
        unloaded: bool,
    ) -> Action {
        let Some(best) = caps.best() else {
            return Action::Wait;
        };
        let mut possible = caps.gears[1..]
            .iter()
            .flatten()
            .copied()
            .filter(|g| measured_mv.and_then(|mv| g.budget_mv(mv)).is_some());
        // Cable drop and transient tolerances can overlap. A reading in 2 windows cannot
        // identify the active profile.
        let observed = possible.next().filter(|_| possible.next().is_none());
        if unloaded
            && (self.requested_mv != best.nominal_mv()
                || (measured_mv.is_some() && observed != Some(best)))
        {
            return self.request(best.selector, now_ms, unloaded);
        }
        if self.settling(now_ms) {
            return Action::Wait;
        }
        // Keep the existing input voltage while target or CM5 power depends on it.
        match observed {
            Some(g) if self.requested_mv == 0 || self.requested_mv == g.nominal_mv() => {
                Action::Confirm(g)
            }
            _ => Action::Wait,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pdo(mv: u32, ma: u32) -> u32 {
        ((mv / 50) << 10) | (ma / 10)
    }

    fn registers(objects: &[u32]) -> [u8; 30] {
        let mut bytes = [0; 30];
        let header = Header(0)
            .with_message_type_raw(1)
            .with_port_power_role(PowerRole::Source)
            .with_num_objects(objects.len() as u8);
        bytes[..2].copy_from_slice(&header.0.to_le_bytes());
        for (dest, pdo) in bytes[2..].as_chunks_mut::<4>().0.iter_mut().zip(objects) {
            *dest = pdo.to_le_bytes();
        }
        bytes
    }

    #[test]
    fn highest_usable_power_wins_and_both_current_limits_apply() {
        let src = registers(&[
            pdo(5000, 3000),
            pdo(9000, 3000),
            pdo(15_000, 3000),
            pdo(20_300, 4700),
            pdo(28_000, 5000),
            3 << 30,
        ]);
        let caps = Capabilities::decode(&src).unwrap();
        assert!(!caps.unconstrained);
        let gear = caps.best().unwrap();
        assert_eq!(gear.nominal_mv(), 20_000);
        assert_eq!(gear.budget_mv(20_280), Some(19_691));
        assert_eq!(gear.budget_mv(19_770), Some(19_691));
        assert_eq!(gear.budget_mv(21_500), Some(19_691));
        assert_eq!(gear.budget_mv(21_501), None);
        assert_eq!(gear.budget_mv(17_753), Some(19_691));
        assert_eq!(gear.budget_mv(17_752), None);
        assert_eq!(gear.current_50ma(100), Some(94));
        assert_eq!(gear.current_50ma(60), Some(60));
        assert_eq!(gear.current_50ma(0), None);
        assert_eq!(gear.current_50ma(101), None);
        assert_eq!(gear.current_50ma(255), None);
        let src = registers(&[pdo(5000, 3000), pdo(15_000, 3000), pdo(20_000, 2000)]);
        assert_eq!(
            Capabilities::decode(&src)
                .unwrap()
                .best()
                .unwrap()
                .nominal_mv(),
            15_000
        );
    }

    #[test]
    fn the_isolated_input_can_negotiate_but_only_the_adc_can_qualify_a_stage() {
        let caps = Capabilities::decode(&registers(&[
            pdo(5000, 3000),
            pdo(9000, 3000),
            pdo(15_000, 2000),
            pdo(20_000, 1500),
        ]))
        .unwrap();
        let mut selection = Selection::default();
        assert_eq!(selection.select(&caps, None, 0, true), Action::Request(4));
        assert_eq!(selection.select(&caps, None, 600, true), Action::Wait);
        assert_eq!(
            caps.presence_budget_mw(30),
            Some(crate::power::power_budget_mw(8730, 30, false))
        );
        assert_eq!(caps.presence_budget_mw(0), None);
        assert_eq!(
            selection.select(&caps, Some(20_100), 650, false),
            Action::Confirm(caps.best().unwrap())
        );
    }

    #[test]
    fn source_header_and_unambiguous_fixed_gears_are_required() {
        let first = pdo(5000, 3000);
        let nine = pdo(9000, 3000);
        let mut src = registers(&[first, nine]);
        for (byte, bit) in [(0, 1), (1, 1), (1, 0x80)] {
            src[byte] ^= bit;
            assert!(Capabilities::decode(&src).is_none());
            src[byte] ^= bit;
        }
        for objects in [&[][..], &[nine], &[first, nine, pdo(9100, 3000)]] {
            assert!(Capabilities::decode(&registers(objects)).is_none());
        }
        let invalid = registers(&[first, pdo(9000, 5010), pdo(28_000, 3000), 3 << 30]);
        assert!(Capabilities::decode(&invalid).unwrap().best().is_none());
    }

    #[test]
    fn overlapping_loaded_input_windows_do_not_confirm_either_gear() {
        let caps = Capabilities::decode(&registers(&[
            pdo(5000, 3000),
            pdo(12_000, 3000),
            pdo(15_000, 3000),
        ]))
        .unwrap();
        let mut selection = Selection::default();
        assert_eq!(
            selection.select(&caps, Some(13_000), 0, false),
            Action::Wait
        );
        assert_eq!(
            selection.select(&caps, Some(12_000), 1, true),
            Action::Request(3)
        );
        assert_eq!(
            selection.select(&caps, Some(13_000), 600, false),
            Action::Wait
        );
        assert_eq!(
            selection.select(&caps, Some(13_200), 601, false),
            Action::Confirm(caps.best().unwrap())
        );
    }

    #[test]
    fn switch_only_unloaded_and_confirm_after_a_fresh_transition() {
        let caps = Capabilities::decode(&registers(&[
            pdo(5000, 3000),
            pdo(9000, 3000),
            pdo(20_000, 4700),
        ]))
        .unwrap();
        let mut selection = Selection::default();
        let Action::Confirm(gear) = selection.select(&caps, Some(8900), 0, false) else {
            panic!()
        };
        assert_eq!(gear.nominal_mv(), 9000);
        assert_eq!(
            selection.select(&caps, Some(8900), 1, true),
            Action::Request(4)
        );
        assert_eq!(
            selection.select(&caps, Some(20_200), 150, true),
            Action::Wait
        );
        assert_eq!(selection.select(&caps, Some(8900), 700, true), Action::Wait);
        assert_eq!(
            selection.select(&caps, Some(8900), 1001, false),
            Action::Wait
        );
        assert_eq!(
            selection.select(&caps, Some(8900), 1002, true),
            Action::Request(4)
        );
        assert_eq!(
            selection.select(&caps, Some(20_280), 1552, true),
            Action::Confirm(caps.best().unwrap())
        );
        assert_eq!(selection.recover_epr(3000, false), Action::Wait);
        assert_eq!(selection.recover_epr(3001, true), Action::Request(4));
        assert_eq!(selection.requested_mv(), 20_000);
    }

    #[test]
    fn disconnect_and_reconnect_reselect_without_resetting_the_board() {
        let caps = Capabilities::decode(&registers(&[pdo(5000, 3000) | 1 << 27, pdo(9000, 3000)]))
            .unwrap();
        assert!(caps.unconstrained);
        let mut selection = Selection::default();
        assert_eq!(
            selection.select(&caps, Some(8900), 0, true),
            Action::Request(1)
        );
        assert!(selection.settling(549));
        assert!(!selection.settling(550));
        assert_eq!(
            selection.select(&caps, Some(8900), 550, true),
            Action::Confirm(caps.best().unwrap())
        );
        selection.forget_request();
        assert_eq!(selection.requested_mv(), 0);
        let caps = Capabilities::decode(&registers(&[pdo(5000, 3000), pdo(12_000, 1500)])).unwrap();
        assert_eq!(selection.select(&caps, Some(8900), 900, true), Action::Wait);
        assert_eq!(
            selection.select(&caps, Some(8900), 1000, true),
            Action::Request(2)
        );
        assert_eq!(
            selection.select(&caps, Some(12_040), 1550, true),
            Action::Confirm(caps.best().unwrap())
        );
    }
}
