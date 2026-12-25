use embassy_time::Timer;
use heapless::Vec;
use iasis_protocol::PortError;

use crate::{board::Controls, bus::Bus};

// Chain order is U1181 QA–QH then U1182 QA–QH. U1181 QH selects the external host. U1182 QA
// and QE–QH control discharge, QB/QC set the current limit and QD enables the shared rail.
const HOST_EXT: u16 = 1 << 7;
pub const PD_INPUT_OFF: u16 = 1 << 5;
pub const PORT_STAGES_OFF: u16 = 1 << 6;
const HOST_TARGET_EN: u16 = 1 << 11;
const HOST_LIMIT_MASK: u16 = 3 << 9;
const DISCHARGE: [u16; 5] = [1 << 8, 1 << 12, 1 << 13, 1 << 14, 1 << 15];

/// The port stages after a policy write.
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Stages {
    /// Leaving reset. They need 10 ms before a port configures one.
    Starting,
    Unchanged,
}

pub struct Outputs {
    expander: u8,
    shift_known: bool,
}

impl Outputs {
    pub async fn power_policy(
        &mut self,
        bus: &mut Bus,
        controls: &mut Controls,
        stages: bool,
        isolate_input: bool,
        tier: Option<iasis_firmware::power::HostLimit>,
    ) -> Result<Stages, PortError> {
        // Keep the host eFuse inputs biased on external power. OUT can be at most 21 V above
        // IN. Revoke host power with the individual port enables.
        let bits = tier.map_or(0, |tier| u16::from(tier.bits) << 9);
        let inhibit = if stages { 0 } else { PORT_STAGES_OFF };
        let value = (controls.shift & !(HOST_LIMIT_MASK | PORT_STAGES_OFF | PD_INPUT_OFF))
            | bits
            | HOST_TARGET_EN
            | inhibit
            | if isolate_input { PD_INPUT_OFF } else { 0 };
        if (controls.shift ^ value) & PD_INPUT_OFF != 0 && bits != controls.shift & HOST_LIMIT_MASK
        {
            // Isolate the input before raising the limit. Set a funded limit before
            // reconnecting it. Keep the stages in reset through both writes.
            let isolated_bits = if isolate_input {
                controls.shift & HOST_LIMIT_MASK
            } else {
                bits
            };
            let isolated =
                (value & !HOST_LIMIT_MASK) | isolated_bits | PD_INPUT_OFF | PORT_STAGES_OFF;
            self.latch(bus, controls, isolated).await?;
        }
        let releasing_stages =
            (!self.shift_known || controls.shift & PORT_STAGES_OFF != 0) && inhibit == 0;
        self.latch(bus, controls, value).await?;
        Ok(if releasing_stages {
            Stages::Starting
        } else {
            Stages::Unchanged
        })
    }

    pub async fn upstream_orientation(
        &mut self,
        bus: &mut Bus,
        cc1: bool,
    ) -> Result<(), PortError> {
        let value = (self.expander & !4) | if cc1 { 4 } else { 0 };
        bus.write(0x20, &[1, value]).await?;
        let direction = bus.register(0x20, 3).await?;
        bus.write(0x20, &[3, direction & !4]).await?;
        self.expander = value;
        Ok(())
    }

    pub async fn hub_run(&mut self, bus: &mut Bus, run: bool) -> Result<(), PortError> {
        let direction = bus.register(0x20, 3).await?;
        if run {
            return bus.write(0x20, &[3, direction | 0x10]).await;
        }
        let value = self.expander & !0x10;
        bus.write(0x20, &[1, value]).await?;
        bus.write(0x20, &[3, direction & !0x10]).await?;
        self.expander = value;
        Ok(())
    }

    pub async fn new(bus: &mut Bus, controls: &mut Controls) -> Result<Self, PortError> {
        bus.select(None).await?;
        let mut value = bus.register(0x20, 1).await?;
        let direction = bus.register(0x20, 3).await?;
        // Only P0, P1 and P3 drive the shift registers. Preserve hub-run and orientation
        // pins.
        value &= !0x0b;
        bus.write(0x20, &[1, value]).await?;
        bus.write(0x20, &[3, direction & !0x0b]).await?;
        let mut outputs = Self {
            expander: value,
            shift_known: false,
        };
        let initial = (controls.shift & HOST_EXT) | HOST_TARGET_EN | PORT_STAGES_OFF;
        outputs.latch(bus, controls, initial).await?;
        controls.enable_shift();
        // Hold EN low with external VCC present before MODE detection. The
        // common host rail also needs time to settle before a target can start.
        Timer::after_millis(10).await;
        Ok(outputs)
    }

    async fn latch(
        &mut self,
        bus: &mut Bus,
        controls: &mut Controls,
        value: u16,
    ) -> Result<(), PortError> {
        if self.shift_known && value == controls.shift {
            return Ok(());
        }
        // A failed I²C write may have clocked the latch. Rewrite the whole word on
        // recovery.
        self.shift_known = false;
        // U1181 QH' feeds U1182. Bit 15 must shift out first. The expander moves its pins on
        // each byte's acknowledge, so 1 transfer clocks the whole word. Repeating it after a
        // timeout is safe, since the outputs only change on the latch edge at its end.
        let idle = self.expander & !0x0b;
        let mut levels = Vec::<u8, 36>::new();
        let _ = levels.push(1);
        for bit in (0..16).rev() {
            let data = idle | ((value >> bit) & 1) as u8;
            let _ = levels.extend_from_slice(&[data, data | 2]);
        }
        let _ = levels.extend_from_slice(&[idle, idle | 8, idle]);
        bus.write(0x20, &levels).await?;
        controls.shift = value;
        self.shift_known = true;
        Ok(())
    }

    pub async fn high_voltage(
        &mut self,
        bus: &mut Bus,
        controls: &mut Controls,
        index: usize,
        high: bool,
    ) -> Result<(), PortError> {
        if index >= DISCHARGE.len() {
            return Err(PortError::Protocol);
        }
        // U1181 QA..QE switch the corresponding LM74502 OV divider.
        self.set_bit(bus, controls, 1 << index, high).await
    }

    pub async fn discharge(
        &mut self,
        bus: &mut Bus,
        controls: &mut Controls,
        port: usize,
        enabled: bool,
    ) -> Result<(), PortError> {
        self.set_bit(bus, controls, DISCHARGE[port], enabled).await
    }

    async fn set_bit(
        &mut self,
        bus: &mut Bus,
        controls: &mut Controls,
        bit: u16,
        enabled: bool,
    ) -> Result<(), PortError> {
        let value = if enabled {
            controls.shift | bit
        } else {
            controls.shift & !bit
        };
        self.latch(bus, controls, value).await
    }
}
