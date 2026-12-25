//! How logs and status name protocol values.

use core::fmt;

use crate::{
    CommandError, CommandResult, DebugActions, Gesture, HardwareId, I2cFailure, I2cOperation, Link,
    LogLevel, Orientation, PortAction, PortError, PortFaults, PortState, StepKind, Supply,
};

impl fmt::Display for HardwareId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::V1_0_0 => f.write_str("1.0.0"),
            Self(id) => write!(f, "0x{id:04x}"),
        }
    }
}

/// Thousandths as a decimal, such as 20010 mV as `20.01`.
pub struct Milli(pub u32);

impl fmt::Display for Milli {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{:02}", self.0 / 1000, self.0 % 1000 / 10)
    }
}

/// An optional reading with its unit, such as `5891mV`, or `none`.
pub struct Reading<T>(pub Option<T>, pub &'static str);

impl<T: fmt::Display> fmt::Display for Reading<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Some(value) => write!(f, "{value}{}", self.1),
            None => f.write_str("none"),
        }
    }
}

/// The ports in a mask, such as `ports 1, 3`.
pub struct PortMask(pub u8);

impl fmt::Display for PortMask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ports")?;
        let mut before = "";
        for port in (0..8).filter(|port| self.0 & (1 << port) != 0) {
            write!(f, "{before} {}", port + 1)?;
            before = ",";
        }
        if self.0 == 0 {
            f.write_str(" none")?;
        }
        Ok(())
    }
}

/// [`crate::Status::host_allowance_ma`].
pub struct HostRp(pub u16);

impl fmt::Display for HostRp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            0 => f.write_str("default USB power or no valid reading"),
            milliamps => write!(f, "{}A", Milli(milliamps.into())),
        }
    }
}

macro_rules! named {
    ($($kind:ident { $($value:pat => $name:literal,)+ })+) => {$(
        impl fmt::Display for $kind {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                use $kind::*;
                f.write_str(match self { $($value => $name,)+ })
            }
        }
    )+};
}

named! {
    StepKind {
        Restore => "Restore",
        Revive => "Revive",
        CheckSetup => "Check setup",
        SetRegion => "Set region",
        Activate => "Activate",
        RequestEnrollment => "Request enrollment",
    }
    PortState {
        Disabled => "disabled",
        WaitingPower => "waiting for power",
        Unattached => "unattached",
        Debouncing => "debouncing CC",
        Starting => "starting VBUS",
        Ready => "attached, no PD contract",
        Contract => "attached, PD contract",
        Supplying => "supplying power",
        Discharging => "releasing the port",
        Fault => "held off after a fault",
    }
    Orientation {
        Cc1 => "CC1",
        Cc2 => "CC2",
    }
    Link {
        Down => "none",
        Usb2 => "USB 2",
        Usb3 => "USB 3",
    }
    Supply {
        Off => "off",
        HostPresence => "host power",
        External => "external power",
    }
    Gesture {
        Dfu => "DFU",
        Restart => "restart",
        Restore => "identify for restore",
    }
    PortAction {
        Enable(_) => "power on",
        Disable => "power off",
        PowerCycle => "cycle power",
        Dfu => "DFU",
        Restart => "restart",
        MapDebugUsb => "map Debug USB",
        UnmapDebugUsb => "unmap Debug USB",
    }
    CommandError {
        StaleAttachment => "attachment changed",
        NotReady => "port not ready",
        Busy => "port busy",
        Hardware => "hardware error",
        Transmission => "PD transmission failed",
        Unsupported => "not offered by the target",
        Mapping => "target reported a different Debug USB mapping",
        StalePolicy => "the power supply setting changed",
        NeedsExternalPower => "connect a suitable supply to PD IN",
        VoltageUnavailable => "the current PD IN profile supports outputs up to 9 V",
        InsufficientPower => "not enough power available",
        ReallocatingPower => "redistributing power",
    }
}

impl fmt::Display for LogLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Error => "ERROR",
            Self::Warning => "WARN",
            Self::Info => "INFO",
        })
    }
}

impl fmt::Display for CommandResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Idle => "idle",
            Self::Pending => "pending",
            Self::Complete => "complete",
            Self::Acknowledged => "GoodCRC received",
            Self::Unconfirmed => "delivery unconfirmed",
            Self::Failed(error) => return write!(f, "failed: {error}"),
        })
    }
}

impl fmt::Display for DebugActions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pending => f.write_str("not read"),
            Self::Silent => f.write_str("no action list"),
            Self::Listed(actions) => {
                let mut before = "";
                for action in actions.iter().filter(|action| **action != 0) {
                    write!(f, "{before}{action:04x}")?;
                    before = " ";
                }
                Ok(())
            }
        }
    }
}

impl fmt::Display for PortFaults {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pin = |asserted| if asserted { "asserted" } else { "clear" };
        write!(
            f,
            "power fault pin {}, CC fault pin {}",
            pin(self.power),
            pin(self.cc)
        )
    }
}

impl fmt::Display for I2cOperation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { register } => write!(f, "reading register {register:#04x}"),
            Self::Write { register: None } => f.write_str("writing"),
            Self::Write {
                register: Some(register),
            } => write!(f, "writing register {register:#04x}"),
            Self::Select { mask } => write!(f, "selecting mux channels {mask:#04x}"),
            Self::DisplayWrite { control } => write!(f, "writing to the display ({control:#04x})"),
        }
    }
}

impl fmt::Display for I2cFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAcknowledge => f.write_str("no ACK"),
            Self::ArbitrationLoss => f.write_str("lost arbitration"),
            Self::TxNotEmpty(left) => write!(f, "aborted with {left} bytes to send"),
            Self::OtherAbort(reason) => write!(f, "abort {reason:#x}"),
            Self::InvalidTransfer => f.write_str("invalid transfer"),
            Self::Timeout => f.write_str("timeout"),
        }
    }
}

/// [`PortError::text`] with its readings.
impl fmt::Display for PortError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.text())?;
        match self {
            Self::I2c {
                address,
                operation,
                failure,
                exposed_channels,
            } => write!(
                f,
                " {operation} at {address:#04x}: {failure}, mux channels {exposed_channels:#04x}"
            ),
            Self::Isolated { channel } => write!(f, ", mux channel {channel}"),
            Self::PortProtection {
                pins,
                converter_status,
            } => {
                // Only these tripped it. The other pin can be asserted too.
                f.write_str(match (pins.power, pins.cc) {
                    (true, true) => " by the power and CC fault pins",
                    (true, false) => " by the power fault pin",
                    (false, true) => " by the CC fault pin",
                    (false, false) => "",
                })?;
                match converter_status {
                    Some(status) => write!(f, ", converter status {status:#04x}"),
                    None => Ok(()),
                }
            }
            Self::ConverterStatus { raw } => write!(f, ", status {raw:#04x}"),
            Self::ConverterMode {
                raw,
                expected,
                mask,
            } => write!(
                f,
                ", read {raw:#04x}, expected {expected:#04x} with mask {mask:#04x}"
            ),
            Self::ConverterCurrentLimitDisabled { raw } => write!(f, ", read {raw:#04x}"),
            Self::StageReadback {
                register,
                raw,
                expected,
            } => write!(
                f,
                ", register {register:#04x} read {raw:#06x}, expected {expected:#06x}"
            ),
            Self::Adc
            | Self::Voltage
            | Self::Short
            | Self::DischargeTimeout
            | Self::Protocol
            | Self::PdTimeout => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use std::string::ToString;

    #[test]
    fn milli_and_port_masks_format_for_logs() {
        assert_eq!(Milli(20_010).to_string(), "20.01");
        assert_eq!(Milli(900).to_string(), "0.90");
        assert_eq!(PortMask(0b0_0101).to_string(), "ports 1, 3");
        assert_eq!(PortMask(0).to_string(), "ports none");
    }

    #[test]
    fn an_error_keeps_its_readings() {
        let error = PortError::I2c {
            address: 0x22,
            operation: I2cOperation::Read { register: 0x42 },
            failure: I2cFailure::OtherAbort(0x1234),
            exposed_channels: 0x08,
        };
        let text = error.to_string();
        for reading in ["0x22", "0x42", "0x1234", "0x08"] {
            assert!(text.contains(reading), "{text}");
        }
    }

    #[test]
    fn a_protection_trip_names_only_the_pin_that_tripped() {
        let tripped = |power, cc| {
            PortError::PortProtection {
                pins: PortFaults { power, cc },
                converter_status: Some(0x40),
            }
            .to_string()
        };
        let power = tripped(true, false);
        assert!(power.contains("power") && !power.contains("CC"), "{power}");
        assert!(power.contains("0x40"), "{power}");
        let cc = tripped(false, true);
        assert!(cc.contains("CC") && !cc.contains("power"), "{cc}");
    }
}
