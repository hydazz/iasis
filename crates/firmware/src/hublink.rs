//! USB7206C downstream link monitoring. Addressing the hub after autonomous attach holds
//! SCL low until reset. Enable the I²C interface at reset before reading link state.

use core::fmt;

use embassy_time::{Duration, Instant, Timer};
use iasis_firmware::hub;
use iasis_protocol::{Link, Milli, PORT_COUNT, PortError};

use crate::{
    bus::{Bus, SharedIo},
    log::log,
    outputs::Outputs,
};

/// Space out the reads that USB events ask for.
pub const APART: Duration = Duration::from_millis(100);

/// A register read that USB events asked for.
#[derive(Clone, Copy)]
pub struct Wanted {
    event: &'static str,
    at: Instant,
    /// Events covered by this read.
    count: u16,
}

impl Wanted {
    /// Keep the newest event, so the log gives the read's age from there.
    pub fn after(before: Option<Self>, event: &'static str) -> Self {
        Self {
            event,
            at: Instant::now(),
            count: before.map_or(1, |before| before.count.saturating_add(1)),
        }
    }
}

const CHANNEL: u8 = 6;
const LISTEN: Duration = Duration::from_millis(300);

async fn read(bus: &mut Bus, register: u32, data: &mut [u8]) -> Result<(), PortError> {
    bus.select(Some(CHANNEL)).await?;
    bus.write(hub::ADDRESS, &hub::read_block(register, data.len() as u8))
        .await?;
    bus.write(hub::ADDRESS, &hub::ACCESS).await?;
    // The result starts with a byte count.
    let mut reply = [0; 5];
    bus.read_at(hub::ADDRESS, &hub::RESULT, &mut reply[..=data.len()])
        .await?;
    data.copy_from_slice(&reply[1..=data.len()]);
    Ok(())
}

async fn write(bus: &mut Bus, register: u32, value: u8) -> Result<(), PortError> {
    bus.select(Some(CHANNEL)).await?;
    bus.write(hub::ADDRESS, &hub::write_block(register, value))
        .await?;
    bus.write(hub::ADDRESS, &hub::ACCESS).await
}

async fn configure(bus: &mut Bus, outputs: &mut Outputs) -> Result<(), PortError> {
    bus.select(None).await?;
    outputs.hub_run(bus, false).await?;
    Timer::after_millis(10).await;
    // The hub samples the pull-ups as it leaves reset. Keep its mux channel open until USB
    // attach.
    bus.select(Some(CHANNEL)).await?;
    outputs.hub_run(bus, true).await?;
    Timer::after(LISTEN).await;
    for (register, mask) in [
        (hub::USB2_NON_REMOVABLE, hub::MANAGEMENT_PORT),
        (hub::RUNTIME_FLAGS, hub::BYPASS_MCU_SUSPEND),
    ] {
        let mut flags = [0];
        read(bus, register, &mut flags).await?;
        write(bus, register, flags[0] | mask).await?;
    }
    write(bus, hub::I2S_FEATURES, 0).await?;
    // USB 2 accounts for the board and both captive devices on Default USB power.
    // SuperSpeed adds just the upstream link (~0.51 W typical with conversion,
    // USB7206C Table 9-2). Budget one unit load per hub in whole descriptor units.
    const USB2_UNIT_MA: u8 = 100;
    const SUPERSPEED_UNIT_MA: u8 = 150;
    write(bus, hub::USB2_MAX_POWER, USB2_UNIT_MA / 2).await?;
    write(bus, hub::USB2_CONTROLLER_CURRENT, USB2_UNIT_MA).await?;
    write(bus, hub::USB3_MAX_POWER, SUPERSPEED_UNIT_MA / 8).await?;
    bus.write(hub::ADDRESS, &hub::ATTACH).await
}

/// Resets all USB links. If I²C setup fails, let the hub attach autonomously.
pub async fn start(bus: &mut Bus, outputs: &mut Outputs) -> bool {
    let configured = configure(bus, outputs).await.is_ok();
    let _ = bus.select(None).await;
    if !configured {
        let _ = outputs.hub_run(bus, false).await;
        Timer::after_millis(10).await;
        let _ = outputs.hub_run(bus, true).await;
    }
    configured
}

/// Release the bus between registers so a target's PD reply can get through.
pub async fn links(io: &SharedIo) -> Option<[Link; PORT_COUNT]> {
    let mut usb2 = [0; 2];
    let mut usb3 = [0; 2];
    read(&mut io.lock().await.bus, hub::USB2_SPEEDS, &mut usb2)
        .await
        .ok()?;
    read(&mut io.lock().await.bus, hub::USB3_SPEEDS, &mut usb3)
        .await
        .ok()?;
    Some(hub::links(usb2, usb3))
}

async fn state(io: &SharedIo) -> Result<hub::State, PortError> {
    let mut links = [0; 2];
    let mut usb2 = [0; 4];
    let mut usb3 = [0; 3];
    read(&mut io.lock().await.bus, hub::USB2_LINK_STATES, &mut links).await?;
    read(&mut io.lock().await.bus, hub::USB2_STATUS, &mut usb2).await?;
    read(&mut io.lock().await.bus, hub::USB3_STATUS, &mut usb3).await?;
    Ok(hub::State { links, usb2, usb3 })
}

/// Register values reflect the time of the I²C read. Log its delay from the USB event.
pub async fn log_state(io: &SharedIo, wanted: Wanted) {
    let Wanted { event, at, count } = wanted;
    let began = at.elapsed().as_micros();
    let state = state(io).await;
    let ended = at.elapsed().as_micros();
    let when = When {
        began: Milli(began as u32),
        ended: Milli(ended as u32),
        event,
        count,
    };
    match state {
        Ok(state) => {
            log!(Info, "USB7206C USB 2 {when}: {}", hub::Usb2(state));
            log!(Info, "USB7206C USB 3 {when}: {}", hub::Usb3(state));
        }
        Err(error) => log!(Warning, "USB7206C unreadable {when}: {error}"),
    }
}

/// When a register read ran, in milliseconds after the event.
struct When {
    began: Milli,
    ended: Milli,
    event: &'static str,
    count: u16,
}

impl fmt::Display for When {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            began,
            ended,
            event,
            count,
        } = self;
        write!(f, "{began}-{ended} ms after {event}")?;
        match count {
            0 | 1 => Ok(()),
            count => write!(f, ", the latest of {count} events"),
        }
    }
}
