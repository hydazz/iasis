//! Drive a port as a bench supply. CC stays open and PD off, so nothing about the load
//! matters. The output lasts until the policy, a port command, the power budget or a fault
//! ends it.

use embassy_futures::select::select;
use embassy_time::{Duration, Instant, Timer};
use iasis_firmware::power::{self, SupplyMonitor};
use iasis_pd::Contract;
use iasis_protocol::{Milli, PortError, PortState, Setpoint, Supply};

use super::{End, Port, Share, StageStart, VBUS_ON, until};
use crate::{log::log, phy, stage};

/// The output switch opens from 6.12 V in its low overvoltage range.
const LOW_RANGE_MV: u16 = 5500;

impl Port<'_> {
    /// The policy's setpoint, once the port's share covers all of it.
    fn funded_setpoint(&self) -> Option<Setpoint> {
        let grant = self.shared.grant.get();
        self.shared
            .power_policy
            .get()
            .setpoint()
            .filter(|&setpoint| {
                matches!(grant.share, Share::External { .. })
                    && power::supplied(setpoint).funded(grant.budget_mw(), grant.input_mv)
            })
    }

    fn reserve(&self, contract: Contract) {
        self.enforced.set(contract);
        self.booked.set(true);
        self.publish();
    }

    fn supplying(&self, output: Setpoint) {
        self.shared.awaiting_input.set(false);
        self.shared
            .expected
            .set((Supply::External, output.millivolts));
        self.update(|status| {
            status.state = PortState::Supplying;
            status.contract_mv = output.millivolts;
            status.contract_ma = output.milliamps;
        });
    }

    pub(super) async fn drive(&self) -> Result<End, PortError> {
        self.shared.withdrawn.set(false);
        self.hold(Supply::Off, None);
        phy::release(self.io.lock().await.port(self.index).await?).await?;
        let mut stage = StageStart::Off;
        let mut output = loop {
            if let Some(end) = self.stopping() {
                return Ok(end);
            }
            self.pins()?;
            let funded = self.funded_setpoint();
            // A boot preset's supply waits for an input that covers it, as a sink would.
            let waiting = funded.is_none() && self.shared.awaiting_input.get();
            self.update(|status| {
                status.state = if waiting {
                    PortState::WaitingPower
                } else {
                    PortState::Starting
                };
                status.error = None;
                status.fault_sample = None;
            });
            self.publish();
            if let Some(setpoint) = funded {
                self.hold(Supply::External, None);
                self.reserve(power::supplied(setpoint));
                self.update(|status| status.supply = Supply::External);
                let mut io = self.io.lock().await;
                self.prepare_stage(&mut io, &mut stage, Contract::USB_DEFAULT.limit_ma)
                    .await?;
                if stage.due().is_none() {
                    break setpoint;
                }
            }
            let due = stage.due().filter(|_| funded.is_some());
            select(self.shared.wake.wait(), until(due)).await;
        };
        if !power::safe_zero(self.vbus()) {
            self.io.lock().await.discharge(self.index, true).await?;
            let quiet = self
                .vbus_within(Duration::from_secs(1), power::safe_zero)
                .await;
            self.io.lock().await.discharge(self.index, false).await?;
            if !quiet {
                return Err(PortError::DischargeTimeout);
            }
        }
        // Release has to discharge the port and reset its overvoltage range from here on.
        self.powered.set(true);
        if !self.program(output).await? {
            return Ok(End::PolicyChanged);
        }
        let before = self.shared.vbus.get().conversion;
        Timer::after_millis(power::SUPPLY_SLEW_MS).await;
        {
            let mut io = self.io.lock().await;
            stage::check_status(io.port(self.index).await?).await?;
            if let Some(end) = self.stopping() {
                return Ok(end);
            }
            self.pins()?;
            // No await between checking the exact command, the connector
            // and closing the switch. A newer request restarts in isolation.
            if self.funded_setpoint() != Some(output) {
                return Ok(End::PolicyChanged);
            }
            let reading = self.shared.vbus.get();
            if reading.conversion == before {
                return Err(PortError::Adc);
            }
            if !power::safe_zero(reading.mv) {
                return Err(PortError::DischargeTimeout);
            }
            self.connect(&mut io);
        }
        self.supplying(output);

        let mut high_range = output.millivolts > LOW_RANGE_MV;
        let mut monitor = SupplyMonitor::new((Instant::now() + VBUS_ON).as_micros());
        loop {
            select(self.shared.wake.wait(), self.shared.converted.wait()).await;
            if let Some(end) = self.stopping() {
                return Ok(end);
            }
            self.pins()?;
            if monitor.tripped(Instant::now().as_micros(), output.millivolts, self.vbus()) {
                return Err(PortError::Voltage);
            }
            if power::supply_holds(output.millivolts, self.vbus()) {
                self.complete_cycle();
            }
            if let Some(next) = self.funded_setpoint().filter(|&next| next != output) {
                if !self.program(next).await? {
                    continue;
                }
                self.reserve(power::supplied(next));
                self.supplying(next);
                monitor.step(
                    Instant::now().as_micros(),
                    output.millivolts,
                    next.millivolts,
                );
                high_range |= next.millivolts > LOW_RANGE_MV;
                output = next;
            }
            if high_range
                && output.millivolts <= LOW_RANGE_MV
                && power::supply_holds(output.millivolts, self.vbus())
            {
                self.io.lock().await.high_voltage(self.index, false).await?;
                high_range = false;
            }
        }
    }

    async fn program(&self, setpoint: Setpoint) -> Result<bool, PortError> {
        let mut io = self.io.lock().await;
        if self.stopping().is_some() || self.funded_setpoint() != Some(setpoint) {
            return Ok(false);
        }
        let next = power::supplied(setpoint);
        if next.cost_mw() > self.enforced.get().cost_mw() {
            self.reserve(next);
        }
        if setpoint.millivolts > LOW_RANGE_MV {
            io.high_voltage(self.index, true).await?;
        }
        stage::set_supply(io.port(self.index).await?, setpoint).await?;
        log!(
            Info,
            port self.index,
            "setpoint {}V, current limit {}A",
            Milli(setpoint.millivolts.into()),
            Milli(setpoint.milliamps.into())
        );
        Ok(true)
    }
}
