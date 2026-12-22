//! The hub hardware ID in the RP2354's first user OTP page.

use iasis_protocol::{HardwareId, ThermistorLocation};

/// An aligned pair of 16-bit ECC rows on page 3. The complement completes the record.
pub const ROW: u16 = 0x0c0;

pub fn words(HardwareId(id): HardwareId) -> [u16; 2] {
    [id, !id]
}

pub fn decode([id, check]: [u16; 2]) -> Option<HardwareId> {
    (id != 0 && id != u16::MAX && check == !id).then_some(HardwareId(id))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Hardware {
    pub id: HardwareId,
    /// Thermistors A and B.
    pub thermistors: [ThermistorLocation; 2],
}

/// Hardware this firmware can drive.
pub const SUPPORTED: [Hardware; 1] = [Hardware {
    id: HardwareId::V1_0_0,
    thermistors: [
        ThermistorLocation::Ports1And2Switches,
        ThermistorLocation::CoreRegulator,
    ],
}];

pub fn identify(pair: [u16; 2]) -> Option<Hardware> {
    let id = decode(pair)?;
    SUPPORTED.into_iter().find(|hardware| hardware.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_supported_hardware_starts() {
        for pair in [[0, 0], [1, 0], [1, 1], [42, !42]] {
            assert_eq!(identify(pair), None);
        }
        assert_eq!(
            identify([1, !1]).map(|hardware| hardware.id),
            Some(HardwareId::V1_0_0)
        );
    }

    #[test]
    fn both_rows_are_required() {
        assert_eq!(words(HardwareId::V1_0_0), [1, 0xfffe]);
        assert_eq!(decode([1, 0xfffe]), Some(HardwareId::V1_0_0));
        for pair in [[0, 0], [1, 0], [0, 0xfffe], [0, !0], [!0, 0]] {
            assert_eq!(decode(pair), None);
        }
        for bit in 0..16 {
            assert_eq!(decode([1 ^ (1 << bit), 0xfffe]), None);
            assert_eq!(decode([1, 0xfffe ^ (1 << bit)]), None);
        }
    }
}
