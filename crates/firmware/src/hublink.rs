//! USB7206C downstream link monitoring. Addressing the hub after autonomous attach holds
//! SCL low until reset. Enable the I²C interface at reset before reading link state.

use embassy_time::{Duration, Timer};
use iasis_firmware::hub;
use iasis_protocol::{Link, PORT_COUNT, PortError};

use crate::{
    bus::{Bus, SharedIo},
    outputs::Outputs,
};

const CHANNEL: u8 = 6;
const LISTEN: Duration = Duration::from_millis(300);

async fn read(bus: &mut Bus, register: u32, data: &mut [u8]) -> Result<(), PortError> {
    bus.select(Some(CHANNEL)).await?;
    bus.write(hub::ADDRESS, &hub::read_block(register, data.len() as u8))
        .await?;
    bus.write(hub::ADDRESS, &hub::ACCESS).await?;
    // The result starts with a byte count.
    let mut reply = [0; 3];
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
    write(bus, hub::USB2_MAX_POWER, 100 / 2).await?;
    write(bus, hub::USB2_CONTROLLER_CURRENT, 100).await?;
    write(bus, hub::USB3_MAX_POWER, 240 / 8).await?;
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
