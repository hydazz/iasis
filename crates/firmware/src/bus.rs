use core::{
    cell::{Cell, RefCell},
    future::poll_fn,
    ops::{Deref, DerefMut},
    task::Poll,
};

use embassy_rp::{
    Peri,
    gpio::{Level, Output},
    i2c::{AbortReason, Config, Error, I2c},
    mode::Async,
    peripherals::{I2C0, PIN_1, PIN_24, PIN_25},
    time::Hertz,
};
use embassy_sync::{
    blocking_mutex::raw::NoopRawMutex,
    mutex::{Mutex, MutexGuard, TryLockError},
    waitqueue::MultiWakerRegistration,
};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use iasis_firmware::power::{InputAttempt, Inputs};
use iasis_protocol::{I2cFailure, I2cOperation, PORT_COUNT, PortError, Status};

use crate::{board::Controls, input::Input, log::log, outputs::Outputs};

/// The expander, shift registers and mux share one I²C lock.
pub struct Io {
    pub bus: Bus,
    pub controls: Controls,
    pub outputs: Result<Outputs, PortError>,
    pub inputs: Option<Inputs>,
    pub input: Input,
}

/// How long PD messages can keep other work off the bus. Controllers that never stop
/// interrupting would otherwise starve the policy loop until the watchdog fires.
const PATIENCE: Duration = Duration::from_millis(20);
/// Longer than a port takes to decide its reply to a Request.
const DECISION: Duration = Duration::from_millis(5);

/// Who gets the bus next, first to last.
#[derive(Clone, Copy)]
enum Turn {
    /// Other work that has waited for [`PATIENCE`].
    Overdue,
    Reply,
    Read,
    Other,
}

pub struct SharedIo {
    io: Mutex<NoopRawMutex, Io>,
    /// Callers waiting in each turn.
    claims: [Cell<u8>; Turn::Other as usize + 1],
    /// Counts every lock. A port that has just released the bus lets a waiting port go
    /// before taking it again, so ports that start together attach together.
    taken: Cell<u32>,
    /// Other work leaves the bus free for each port's reply until then.
    replies_due: [Cell<Instant>; PORT_COUNT],
    /// The port tasks and the main task.
    waiting: RefCell<MultiWakerRegistration<{ PORT_COUNT + 1 }>>,
}

/// Counts 1 waiting caller until dropped.
struct Claim<'a> {
    count: &'a Cell<u8>,
    shared: &'a SharedIo,
}

pub struct IoGuard<'a> {
    // Unlocks before the waiting tasks run, since waking only queues them.
    io: MutexGuard<'a, NoopRawMutex, Io>,
    shared: &'a SharedIo,
}

impl SharedIo {
    pub fn new(io: Io) -> Self {
        Self {
            io: Mutex::new(io),
            claims: Default::default(),
            taken: Cell::new(0),
            replies_due: [const { Cell::new(Instant::MIN) }; PORT_COUNT],
            waiting: RefCell::new(MultiWakerRegistration::new()),
        }
    }

    pub async fn lock(&self) -> IoGuard<'_> {
        match with_timeout(PATIENCE, self.take(Turn::Other)).await {
            Ok(guard) => guard,
            Err(_) => self.take(Turn::Overdue).await,
        }
    }

    /// Lock ahead of other work to read a PD message.
    pub async fn read(&self) -> IoGuard<'_> {
        self.take(Turn::Read).await
    }

    /// Keep other work off the bus while `port` decides its reply.
    pub fn expect_reply(&self, port: usize) {
        self.replies_due[port].set(Instant::now() + DECISION);
    }

    /// Lock ahead of reads to send a PD message.
    pub async fn reply(&self, port: usize) -> IoGuard<'_> {
        let guard = self.take(Turn::Reply).await;
        self.replies_due[port].set(Instant::MIN);
        guard
    }

    pub fn try_lock(&self) -> Result<IoGuard<'_>, TryLockError> {
        self.io.try_lock().map(|io| IoGuard { io, shared: self })
    }

    async fn take(&self, turn: Turn) -> IoGuard<'_> {
        let count = &self.claims[turn as usize];
        let (behind, taken) = (count.get() > 0, self.taken.get());
        count.set(count.get() + 1);
        let _claim = Claim {
            count,
            shared: self,
        };
        let next = || {
            let ahead = self.claims[..turn as usize].iter().any(|n| n.get() > 0);
            let expected = || {
                let now = Instant::now();
                self.replies_due.iter().any(|due| now < due.get())
            };
            let waiting = || behind && count.get() > 1 && taken == self.taken.get();
            !ahead && !(matches!(turn, Turn::Other) && (expected() || waiting()))
        };
        poll_fn(|cx| {
            if next()
                && let Ok(guard) = self.try_lock()
            {
                self.taken.set(self.taken.get().wrapping_add(1));
                return Poll::Ready(guard);
            }
            self.waiting.borrow_mut().register(cx.waker());
            Poll::Pending
        })
        .await
    }

    fn wake(&self) {
        self.waiting.borrow_mut().wake();
    }
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.count.set(self.count.get() - 1);
        self.shared.wake();
    }
}

impl Deref for IoGuard<'_> {
    type Target = Io;

    fn deref(&self) -> &Io {
        &self.io
    }
}

impl DerefMut for IoGuard<'_> {
    fn deref_mut(&mut self) -> &mut Io {
        &mut self.io
    }
}

impl Drop for IoGuard<'_> {
    fn drop(&mut self) {
        self.shared.wake();
    }
}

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

    /// Sample the expander and the host's FUSB302B.
    pub async fn sample_root(&mut self, status: &mut Status) {
        let bus = &mut self.bus;
        self.inputs = None;
        status.upstream_fusb_device_id = None;
        status.i2c_root_fault = bus.select(None).await.is_err();
        if !status.i2c_root_fault {
            self.inputs = bus.register(0x20, 0).await.ok().map(Inputs);
            status.i2c_root_fault |= self.inputs.is_none();
            if bus.select(Some(5)).await.is_ok() {
                status.upstream_fusb_device_id = bus.register(0x22, 1).await.ok();
            }
        }
    }

    /// Sample the input controller. It can change the input voltage, so `status` needs the
    /// ports' current supplies.
    pub async fn sample_input(&mut self, status: &mut Status, attempt: InputAttempt) {
        let bus = &mut self.bus;
        self.input.forget(status);
        let mut contract = None;
        if !status.i2c_root_fault {
            let isolated = self.controls.shift & crate::outputs::PD_INPUT_OFF != 0;
            contract = self
                .input
                .sample(bus, status, self.inputs, isolated, attempt)
                .await;
            status.i2c_root_fault |= bus.select(None).await.is_err();
        }
        status.i2c_timeouts = bus.timeouts;
        status.i2c_recoveries = bus.recoveries;
        status.i2c_isolated = bus.isolated;
        status.i2c_root_fault |= bus.faulted();
        status.input_requested_mv = self.input.requested_mv();
        if let Some(contract) = contract.filter(|_| !status.i2c_root_fault) {
            self.input.confirm(contract, status);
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
