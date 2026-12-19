use embassy_rp::{
    Peri,
    gpio::{Level, Output},
    i2c::{AbortReason, Config, Error, I2c},
    mode::Async,
    peripherals::{I2C0, PIN_1, PIN_24, PIN_25},
    time::Hertz,
};
use embassy_sync::{blocking_mutex::raw::NoopRawMutex, mutex::Mutex};
use embassy_time::{Duration, Timer, with_timeout};
use iasis_firmware::power::{InputAttempt, Inputs};
use iasis_protocol::{I2cFailure, I2cOperation, PortError, Status};

use crate::{board::Controls, brick::Brick, log::log, outputs::Outputs};

/// The expander, shift registers and mux share one I²C lock.
pub struct Io {
    pub bus: Bus,
    pub controls: Controls,
    pub outputs: Result<Outputs, PortError>,
    pub inputs: Option<Inputs>,
    pub brick: Brick,
}

pub type SharedIo = Mutex<NoopRawMutex, Io>;

impl Io {
    pub async fn port(&mut self, index: usize) -> Result<&mut Bus, PortError> {
        self.bus.select(Some(index as u8)).await?;
        Ok(&mut self.bus)
    }

    pub async fn discharge(&mut self, index: usize, enabled: bool) -> Result<(), PortError> {
        self.outputs
            .as_mut()
            .map_err(|error| *error)?
            .discharge(&mut self.bus, &mut self.controls, index, enabled)
            .await
    }

    pub async fn sample(&mut self, status: &mut Status, attempt: InputAttempt) {
        let bus = &mut self.bus;
        self.inputs = None;
        self.brick.forget(status);
        status.upstream_fusb_device_id = None;
        let mut contract = None;
        status.i2c_root_fault = bus.select(None).await.is_err();
        if !status.i2c_root_fault {
            self.inputs = bus.register(0x20, 0).await.ok().map(Inputs);
            status.i2c_root_fault |= self.inputs.is_none();
            if bus.select(Some(5)).await.is_ok() {
                status.upstream_fusb_device_id = bus.register(0x22, 1).await.ok();
            }
            let isolated = self.controls.shift & crate::outputs::PD_INPUT_OFF != 0;
            contract = self
                .brick
                .sample(bus, status, self.inputs, isolated, attempt)
                .await;
            status.i2c_root_fault |= bus.select(None).await.is_err();
        }
        status.i2c_timeouts = bus.timeouts;
        status.i2c_recoveries = bus.recoveries;
        status.i2c_isolated = bus.isolated;
        status.i2c_root_fault |= bus.faulted();
        status.brick_requested_mv = self.brick.requested_mv();
        if let Some(contract) = contract.filter(|_| !status.i2c_root_fault) {
            self.brick.confirm(contract, status);
        }
    }

    pub async fn high_voltage(&mut self, index: usize, high: bool) -> Result<(), PortError> {
        self.outputs
            .as_mut()
            .map_err(|error| *error)?
            .high_voltage(&mut self.bus, &mut self.controls, index, high)
            .await
    }
}

const TRANSFER: Duration = Duration::from_millis(20);

#[derive(Clone, Copy)]
enum Controller {
    Ready,
    Recovering(PortError),
    Stopped(PortError),
}

pub struct Bus {
    i2c: Option<I2c<'static, Async>>,
    peripheral: Peri<'static, I2C0>,
    scl: Peri<'static, PIN_25>,
    sda: Peri<'static, PIN_24>,
    mux_reset: Output<'static>,
    controller: Controller,
    timeouts: u32,
    recoveries: u32,
    isolated: u8,
    exposed: u8,
    /// A failed mux write can leave either selection active.
    selected: Option<u8>,
}

impl Bus {
    pub async fn new(
        peripheral: Peri<'static, I2C0>,
        scl: Peri<'static, PIN_25>,
        sda: Peri<'static, PIN_24>,
        reset: Peri<'static, PIN_1>,
    ) -> Self {
        let mut bus = Self {
            i2c: None,
            peripheral,
            scl,
            sda,
            mux_reset: Output::new(reset, Level::Low),
            controller: Controller::Ready,
            timeouts: 0,
            recoveries: 0,
            isolated: 0,
            exposed: 0,
            selected: None,
        };
        Timer::after_micros(10).await;
        bus.restart();
        bus.mux_reset.set_high();
        Timer::after_micros(10).await;
        bus
    }

    /// Recreating the driver resets the FIFOs, interrupt mask and abort and STOP flags.
    fn restart(&mut self) {
        self.i2c = None;
        let mut config = Config::default();
        config.sda_pullup = false;
        config.scl_pullup = false;
        config.frequency = Hertz::khz(400);
        // Bus owns the pins and peripheral. Dropping the old driver releases the only live
        // copies before these tokens are cloned.
        self.i2c = Some(unsafe {
            I2c::new(
                self.peripheral.clone_unchecked(),
                self.scl.clone_unchecked(),
                self.sda.clone_unchecked(),
                crate::Irqs,
                config,
            )
        });
    }

    pub fn faulted(&self) -> bool {
        !matches!(self.controller, Controller::Ready)
    }

    fn error(&self, address: u8, operation: I2cOperation, failure: I2cFailure) -> PortError {
        PortError::I2c {
            address,
            operation,
            failure,
            exposed_channels: self.exposed,
        }
    }

    async fn prepare(&mut self) -> Result<(), PortError> {
        match self.controller {
            Controller::Ready => Ok(()),
            // A caller may have dropped the future partway through the mux reset.
            Controller::Recovering(error) => self.reset(error).await,
            Controller::Stopped(error) => Err(error),
        }
    }

    /// Isolate every branch that could have been connected when the transfer stalled. The
    /// error names them.
    async fn timeout(&mut self, error: PortError) -> Result<(), PortError> {
        log!(Warning, "{error}; isolating those mux channels");
        self.timeouts = self.timeouts.saturating_add(1);
        self.selected = None;
        self.isolated |= self.exposed;
        self.controller = Controller::Recovering(error);
        self.reset(error).await
    }

    async fn reset(&mut self, error: PortError) -> Result<(), PortError> {
        self.mux_reset.set_low();
        self.restart();
        Timer::after_micros(10).await;
        self.mux_reset.set_high();
        Timer::after_micros(10).await;
        self.exposed = 0;
        self.selected = None;
        let probe = with_timeout(TRANSFER, self.i2c.as_mut().unwrap().write(0x70u8, &[0])).await;
        if matches!(probe, Ok(Ok(()))) {
            self.controller = Controller::Ready;
            self.recoveries = self.recoveries.saturating_add(1);
            log!(Info, "I2C mux answers again after its reset");
            Ok(())
        } else {
            self.controller = Controller::Stopped(error);
            log!(Error, "I2C mux doesn't answer after its reset");
            Err(error)
        }
    }

    pub async fn select(&mut self, channel: Option<u8>) -> Result<(), PortError> {
        let bits = channel.map_or(0, |c| 1 << c);
        if let Some(channel) = channel
            && bits & self.isolated != 0
        {
            return Err(PortError::Isolated { channel });
        }
        self.prepare().await?;
        if self.selected == Some(bits) {
            return Ok(());
        }
        self.selected = None;
        self.exposed |= bits;
        let result = self.write(0x70, &[bits]).await;
        if matches!(
            result,
            Err(PortError::I2c {
                failure: I2cFailure::Timeout,
                ..
            })
        ) && bits == 0
            && !self.faulted()
        {
            // The mux reset already disconnected the stalled branch. Retry the root
            // selection.
            self.write(0x70, &[0]).await?;
        } else {
            result?;
        }
        self.exposed = bits;
        self.selected = Some(bits);
        Ok(())
    }

    async fn transfer(
        &mut self,
        address: u8,
        operation: I2cOperation,
        mut run: impl AsyncFnMut(&mut I2c<'static, Async>) -> Result<(), Error>,
    ) -> Result<(), PortError> {
        self.prepare().await?;
        let mut retried = false;
        loop {
            match with_timeout(TRANSFER, run(self.i2c.as_mut().unwrap())).await {
                Ok(Ok(())) => return Ok(()),
                Err(_) | Ok(Err(Error::Timeout | Error::SDAHeldLow | Error::SCLHeldLow)) => {}
                Ok(Err(e)) => return Err(self.error(address, operation, failure(e))),
            }
            let error = self.error(address, operation, I2cFailure::Timeout);
            self.timeout(error).await?;
            // Repeating an expander write holds the same latch and clock levels.
            if address != 0x20 {
                return Err(error);
            }
            if retried {
                self.controller = Controller::Stopped(error);
                return Err(error);
            }
            retried = true;
        }
    }

    pub async fn write(&mut self, address: u8, bytes: &[u8]) -> Result<(), PortError> {
        let operation = match (address, bytes.first().copied()) {
            (0x70, Some(mask)) => I2cOperation::Select { mask },
            (0x3c | 0x3d, Some(control)) => I2cOperation::DisplayWrite { control },
            (_, register) => I2cOperation::Write { register },
        };
        self.transfer(address, operation, async |i2c| {
            i2c.write(address, bytes).await
        })
        .await
    }

    pub async fn read(
        &mut self,
        address: u8,
        register: u8,
        bytes: &mut [u8],
    ) -> Result<(), PortError> {
        self.read_at(address, &[register], bytes).await
    }

    pub async fn read_at(
        &mut self,
        address: u8,
        pointer: &[u8],
        bytes: &mut [u8],
    ) -> Result<(), PortError> {
        let operation = I2cOperation::Read {
            register: pointer[0],
        };
        self.transfer(address, operation, async |i2c| {
            i2c.write_read(address, pointer, bytes).await
        })
        .await
    }

    pub async fn register(&mut self, address: u8, register: u8) -> Result<u8, PortError> {
        let mut bytes = [0];
        self.read(address, register, &mut bytes).await?;
        Ok(bytes[0])
    }
}

fn failure(error: Error) -> I2cFailure {
    match error {
        Error::Abort(AbortReason::NoAcknowledge) => I2cFailure::NoAcknowledge,
        Error::Abort(AbortReason::ArbitrationLoss) => I2cFailure::ArbitrationLoss,
        Error::Abort(AbortReason::TxNotEmpty(count)) => I2cFailure::TxNotEmpty(count),
        Error::Abort(AbortReason::Other(raw)) => I2cFailure::OtherAbort(raw),
        _ => I2cFailure::InvalidTransfer,
    }
}
