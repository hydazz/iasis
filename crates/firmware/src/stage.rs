use iasis_protocol::{PortError, Setpoint};

use super::bus::Bus;

// With MODE open, the TPS55288 uses external VCC and address 0x75. Use forced PWM across
// the load range to avoid audible pulse skipping and return charge to the input on a
// falling transition.
const ADDRESS: u8 = 0x75;
const MODE: u8 = 6;
const OFF: u8 = 0x3f; // Hiccup protection, discharge and forced PWM while OE is clear.
const ON: u8 = OFF | 0x80;
// Short circuit and overvoltage trip the port. During ordinary current limiting, the
// connector voltage determines whether the port stays on.
const FAULT_BITS: u8 = 0xa0;

fn verify(register: u8, raw: u16, expected: u16) -> Result<(), PortError> {
    if raw != expected {
        return Err(PortError::StageReadback {
            register,
            raw,
            expected,
        });
    }
    Ok(())
}

async fn write_checked(bus: &mut Bus, register: u8, value: u8) -> Result<(), PortError> {
    bus.write(ADDRESS, &[register, value]).await?;
    let raw = bus.register(ADDRESS, register).await?;
    verify(register, raw.into(), value.into())
}

async fn reference(bus: &mut Bus) -> Result<u16, PortError> {
    let mut bytes = [0; 2];
    bus.read(ADDRESS, 0, &mut bytes).await?;
    Ok(u16::from_le_bytes(bytes))
}

/// VOUT_FS=3 gives 0.8 V + code × 20 mV.
fn reference_code(millivolts: u16) -> Result<u16, PortError> {
    match millivolts {
        5000 | 9000 | 15_000 | 20_000 => Ok((iasis_pd::setpoint_mv(millivolts) - 800) / 20),
        _ => Err(PortError::Protocol),
    }
}

async fn set_reference(bus: &mut Bus, code: u16) -> Result<(), PortError> {
    // The high-byte write latches both bytes even when its value stays the same.
    let [low, high] = code.to_le_bytes();
    bus.write(ADDRESS, &[0, low, high]).await?;
    check_reference(bus, code).await
}

async fn check_reference(bus: &mut Bus, code: u16) -> Result<(), PortError> {
    verify(0, reference(bus).await?, code)
}

pub async fn off(bus: &mut Bus) -> Result<(), PortError> {
    write_checked(bus, MODE, OFF).await?;
    // Reading STATUS releases latched faults before the next start.
    status(bus).await?;
    Ok(())
}

pub async fn five_volts(bus: &mut Bus, milliamps: u16) -> Result<(), PortError> {
    let mode = bus.register(ADDRESS, MODE).await?;
    if mode != OFF {
        return Err(PortError::ConverterMode {
            raw: mode,
            expected: OFF,
            mask: u8::MAX,
        });
    }
    // The connector is still isolated. Write registers 0-5 in 1 transfer, which keeps the
    // bus free for other ports' PD replies.
    let code = reference_code(5000)?;
    let [low, high] = code.to_le_bytes();
    let limit = current_limit(milliamps)?;
    // 2.5 mV/µs with a 128 µs OCP response, then the feedback ratio. FB/INT reports short
    // circuit and overvoltage only.
    let settings = [limit, 1, 3, FAULT_BITS];
    let [limit, slew, feedback, faults] = settings;
    bus.write(ADDRESS, &[0, low, high, limit, slew, feedback, faults])
        .await?;
    let mut written = [0; 6];
    bus.read(ADDRESS, 0, &mut written).await?;
    let [low, high, written @ ..] = written;
    verify(0, u16::from_le_bytes([low, high]), code)?;
    for (register, (raw, expected)) in (2..).zip(written.into_iter().zip(settings)) {
        verify(register, raw.into(), expected.into())?;
    }
    write_checked(bus, MODE, ON).await
}

/// The stage enable is shared. Recheck the isolated output's configuration before
/// connecting it to a live 5 V port.
pub async fn check_five_volts(bus: &mut Bus) -> Result<(), PortError> {
    expect_on(bus).await?;
    check_reference(bus, reference_code(5000)?).await?;
    check_status(bus).await
}

pub async fn status(bus: &mut Bus) -> Result<u8, PortError> {
    bus.register(ADDRESS, 7).await
}

pub async fn check_status(bus: &mut Bus) -> Result<(), PortError> {
    let raw = status(bus).await?;
    if raw & FAULT_BITS != 0 {
        return Err(PortError::ConverterStatus { raw });
    }
    Ok(())
}

fn current_limit(milliamps: u16) -> Result<u8, PortError> {
    if milliamps > iasis_pd::Cable::MAX_MA {
        return Err(PortError::Protocol);
    }
    Ok(0x80 | (iasis_pd::nominal_limit_ma(milliamps) / 50) as u8)
}

pub async fn set_contract(bus: &mut Bus, millivolts: u16, milliamps: u16) -> Result<(), PortError> {
    let code = reference_code(millivolts)?;
    let limit = current_limit(milliamps)?;
    expect_on(bus).await?;
    check_status(bus).await?;
    let previous = reference(bus).await?;
    let old_limit = bus.register(ADDRESS, 2).await?;
    if old_limit & 0x80 == 0 {
        return Err(PortError::ConverterCurrentLimitDisabled { raw: old_limit });
    }
    // Keep the old current limit until VBUS settles. A sink can keep drawing through a
    // downward transition, when the new contract may allow more current.
    let slew_limit = if code < previous { old_limit } else { limit };
    write_checked(bus, 2, slew_limit).await?;
    if code != previous {
        set_reference(bus, code).await?;
    }
    Ok(())
}

/// Move to a supply's setpoint, without the voltage and current margins a contract gets.
pub async fn set_supply(bus: &mut Bus, setpoint: Setpoint) -> Result<(), PortError> {
    let code = (setpoint.millivolts - 800) / 20;
    let limit = 0x80 | (setpoint.milliamps / 50) as u8;
    expect_on(bus).await?;
    check_status(bus).await?;
    // Lower either register before raising the other. The reference
    // readback confirms the setting, not the voltage at the connector.
    if limit < bus.register(ADDRESS, 2).await? {
        write_checked(bus, 2, limit).await?;
        set_reference(bus, code).await
    } else {
        set_reference(bus, code).await?;
        write_checked(bus, 2, limit).await
    }
}

pub async fn set_limit(bus: &mut Bus, milliamps: u16) -> Result<(), PortError> {
    write_checked(bus, 2, current_limit(milliamps)?).await
}

// Called after the connector ADC confirms the requested rail, before PS_RDY.
pub async fn settled(bus: &mut Bus, milliamps: u16) -> Result<(), PortError> {
    let limit = current_limit(milliamps)?;
    expect_on(bus).await?;
    check_status(bus).await?;
    write_checked(bus, 2, limit).await?;
    check_status(bus).await
}

// EN reset clears the converter's registers. Never re-enable it behind a closed output
// switch during renegotiation.
async fn expect_on(bus: &mut Bus) -> Result<(), PortError> {
    let mode = bus.register(ADDRESS, MODE).await?;
    if mode != ON {
        return Err(PortError::ConverterMode {
            raw: mode,
            expected: ON,
            mask: u8::MAX,
        });
    }
    Ok(())
}
