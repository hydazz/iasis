//! The hub hardware ID in the RP2354's first user OTP page.

use iasis_protocol::{HardwareId, ThermistorLocation};

pub fn words(HardwareId(id): HardwareId) -> [u16; 2] {
    [id, !id]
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

/// The updater reads this from the UF2 before restarting a running hub.
pub const SUPPORTED_MASK: u32 = {
    let mut mask = 0;
    let mut i = 0;
    while i < SUPPORTED.len() {
        let bit = SUPPORTED[i].id.bit();
        assert!(bit != 0 && mask & bit == 0);
        mask |= bit;
        i += 1;
    }
    mask
};

pub fn identify(pair: [u16; 2]) -> Option<Hardware> {
    let id = HardwareId::from_otp(pair)?;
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
        assert_eq!(HardwareId::from_otp([1, 0xfffe]), Some(HardwareId::V1_0_0));
        for pair in [[0, 0], [1, 0], [0, 0xfffe], [0, !0], [!0, 0]] {
            assert_eq!(HardwareId::from_otp(pair), None);
        }
        for bit in 0..16 {
            assert_eq!(HardwareId::from_otp([1 ^ (1 << bit), 0xfffe]), None);
            assert_eq!(HardwareId::from_otp([1, 0xfffe ^ (1 << bit)]), None);
        }
    }
}
