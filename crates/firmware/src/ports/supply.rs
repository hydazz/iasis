//! Drive a port as a bench supply. CC stays open and PD off, so nothing about the load
//! matters. The output lasts until the policy, a port command, the power budget or a fault
//! ends it.

use embassy_futures::select::select;
use embassy_time::{Duration, Instant, Timer};
use iasis_firmware::{power, rail::OutOfRange};
use iasis_pd::Contract;
use iasis_protocol::{Milli, PortError, PortState, Setpoint, Supply};

use super::{End, Port, SETTLE, Share, StageStart, VBUS_ON, until};
use crate::{log::log, phy, stage};

/// The output switch opens from 6.12 V in its low overvoltage range.
const LOW_RANGE_MV: u16 = 5500;
/// From 5 V to 20 V at 2.5 mV/µs, with room for the converter to settle.
const SLEW: Duration = Duration::from_millis(20);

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
            self.update(|status| {
                status.state = if funded.is_some() {
                    PortState::Starting
                } else {
                    PortState::WaitingPower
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
        self.program(output).await?;
        Timer::after(SLEW).await;
        {
            let mut io = self.io.lock().await;
            stage::check_status(io.port(self.index).await?).await?;
            if let Some(end) = self.stopping() {
                return Ok(end);
            }
            self.pins()?;
            io.controls.target(self.index, Supply::External);
        }
        self.supplying(output);

        let mut high_range = output.millivolts > LOW_RANGE_MV;
        let mut settled = Instant::now() + VBUS_ON;
        let mut out_of_range = OutOfRange::default();
        loop {
            select(self.shared.wake.wait(), self.shared.converted.wait()).await;
            if let Some(end) = self.stopping() {
                return Ok(end);
            }
            self.pins()?;
            if let Some(next) = self.funded_setpoint().filter(|&next| next != output) {
                let (from, to) = (power::supplied(output), power::supplied(next));
                if to.cost_mw() > from.cost_mw() {
                    self.reserve(to);
                }
                self.program(next).await?;
                self.reserve(to);
                self.supplying(next);
                high_range |= next.millivolts > LOW_RANGE_MV;
                output = next;
                settled = Instant::now() + SETTLE;
                out_of_range = OutOfRange::default();
            }
            let now = Instant::now();
            if now < settled {
                continue;
            }
            let held = power::supply_holds(output.millivolts, self.vbus());
            if out_of_range.take(now.as_micros(), Supply::External, held, false) {
                return Err(PortError::Voltage);
            }
            if high_range && held && output.millivolts <= LOW_RANGE_MV {
                self.io.lock().await.high_voltage(self.index, false).await?;
                high_range = false;
            }
        }
    }

    async fn program(&self, setpoint: Setpoint) -> Result<(), PortError> {
        let mut io = self.io.lock().await;
        if setpoint.millivolts > LOW_RANGE_MV {
            io.high_voltage(self.index, true).await?;
        }
        stage::set_supply(io.port(self.index).await?, setpoint).await?;
        log!(
            Info,
            port self.index,
            "supplying {}V, limited to {}A",
            Milli(setpoint.millivolts.into()),
            Milli(setpoint.milliamps.into())
        );
        Ok(())
    }
}
