//! CH224Q fixed-supply negotiation on the charging input.

use embassy_time::Instant;
use iasis_firmware::power::{self, InputAttempt, Inputs};
use iasis_pd::brick::{Action, Capabilities, Gear, Selection};
use iasis_protocol::{Status, Supply};

use crate::bus::Bus;

const CHANNEL: u8 = 7;
const ADDRESS: u8 = 0x22;
const PD_STATUS: u8 = 0x09;
const REQUEST: u8 = 0x0a;
const CURRENT: u8 = 0x50;
const SOURCE_CAPABILITIES: u8 = 0x60;

#[derive(Default)]
pub struct Brick {
    /// The last PD status read, for the log.
    pub pd_status: Option<u8>,
    /// Pending log entry with the requested selector and input voltage at the time.
    pub asked: Option<(u8, u32)>,
    /// Unconstrained Power bit in the 5 V source PDO.
    pub unconstrained: bool,
    selection: Selection,
    gear: Option<Gear>,
    /// Power available for host-powered targets at any eligible input voltage before the
    /// ADC can verify it.
    pub admission_mw: Option<u32>,
}

impl Brick {
    pub fn voltage_mv(&self, status: &Status, bus_faulted: bool) -> Option<u32> {
        if bus_faulted || status.i2c_root_fault || status.brick_input_fault {
            return None;
        }
        status.ch224_current_50ma?;
        self.gear?.budget_mv(u32::from(status.bus_mv?))
    }

    /// Discard the previous contract before sampling. A disconnected controller cannot
    /// revoke it.
    pub fn forget(&mut self, status: &mut Status) {
        self.unconstrained = false;
        self.gear = None;
        self.admission_mw = None;
        status.ch224_current_50ma = None;
        status.brick_source_pdos = [0; 7];
    }

    pub fn requested_mv(&self) -> u16 {
        self.selection.requested_mv()
    }

    pub fn confirm(&mut self, (gear, current): (Gear, u8), status: &mut Status) {
        self.gear = Some(gear);
        status.ch224_current_50ma = Some(current);
    }

    /// Returns the confirmed input profile and its current limit in 50 mA units.
    pub async fn sample(
        &mut self,
        bus: &mut Bus,
        status: &mut Status,
        inputs: Option<Inputs>,
        isolated: bool,
        attempt: InputAttempt,
    ) -> Option<(Gear, u8)> {
        let inputs = inputs?;
        let mv = u32::from(status.bus_mv?);
        let overvoltage = power::brick_overvoltage(status.bus_mv);
        let now = Instant::now().as_millis();
        if attempt == InputAttempt::Rejected {
            if !inputs.brick_power_good() || inputs.brick_fault() {
                self.selection.forget_request();
            }
            return None;
        }
        if !inputs.brick_power_good() && (isolated || mv < 5000) && !self.selection.settling(now) {
            self.selection.forget_request();
        }
        // The controller is unpowered when only the host is attached.
        if !inputs.brick_power_good() && !overvoltage {
            return None;
        }
        bus.select(Some(CHANNEL)).await.ok()?;
        let pd = bus.register(ADDRESS, PD_STATUS).await.ok()?;
        self.pd_status = Some(pd);
        if pd & 0x18 == 0 || inputs.brick_fault() {
            return None;
        }
        let unloaded =
            !status.side_power_enabled && status.ports.iter().all(|p| p.supply != Supply::Brick);
        let action = if overvoltage || pd & 0x10 != 0 {
            // EPR Source_Capabilities has a different layout. Leave EPR before
            // interpreting 0x60 as an SPR Source_Capabilities message.
            self.selection.recover_epr(now, unloaded)
        } else {
            let mut bytes = [0; 30];
            bus.read(ADDRESS, SOURCE_CAPABILITIES, &mut bytes)
                .await
                .ok()?;
            let caps = Capabilities::decode(&bytes)?;
            status.brick_source_pdos = caps.pdos;
            self.unconstrained = caps.unconstrained;
            let can_switch = unloaded
                && attempt != InputAttempt::Qualifying
                && (isolated
                    || status
                        .ports
                        .iter()
                        .all(|p| p.supply != Supply::HostPresence));
            let action = self
                .selection
                .select(&caps, (!isolated).then_some(mv), now, can_switch);
            if action == Action::Wait
                && !self.selection.settling(now)
                && caps
                    .best()
                    .is_some_and(|g| g.nominal_mv() == self.requested_mv())
            {
                // Provisional admission expires if closing the switch did not put the
                // protected bus in the requested voltage window.
                if !isolated && self.selection.retry_due(now) {
                    return None;
                }
                let limit = bus.register(ADDRESS, CURRENT).await.ok()?;
                self.admission_mw = caps.presence_budget_mw(limit);
            }
            action
        };
        match action {
            Action::Request(selector) => {
                self.asked = Some((selector, mv));
                if bus.write(ADDRESS, &[REQUEST, selector]).await.is_err() {
                    self.selection.forget_request();
                }
                None
            }
            Action::Confirm(gear) => {
                let limit = bus.register(ADDRESS, CURRENT).await.ok()?;
                let current = gear.current_50ma(limit)?;
                Some((gear, current))
            }
            Action::Wait => None,
        }
    }
}
