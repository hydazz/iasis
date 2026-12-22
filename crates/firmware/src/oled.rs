use display_interface::{AsyncWriteOnlyDataCommand, DataFormat, DisplayError};
use iasis_firmware::{
    button::Button,
    display::{self, Sleep, View},
};
use iasis_protocol::Status;
use ssd1306::{
    Ssd1306Async,
    command::{AddrMode, CommandAsync},
    prelude::*,
};

use embassy_futures::yield_now;

use crate::bus::SharedIo;

/// Each screen transfer takes under 1 ms at 400 kHz. A PD request on the same bus needs an
/// answer in about 25 ms.
const CHUNK: usize = 32;

pub struct Oled {
    address: Option<u8>,
    pending_pages: u8,
    due: u64,
    frame: Option<View>,
    sleep: Sleep,
    wanted: bool,
    lit: bool,
}

impl Oled {
    pub fn new() -> Self {
        Self {
            address: None,
            pending_pages: 0,
            due: 100,
            frame: None,
            sleep: Sleep::default(),
            wanted: false,
            lit: false,
        }
    }

    /// A hub without a screen is never dark, so its presses still act.
    pub fn dark(&self) -> bool {
        self.address.is_some() && !self.lit
    }

    pub async fn tick(&mut self, io: &SharedIo, status: &Status, button: &Button, now: u64) {
        if io.lock().await.bus.faulted() {
            self.offline(now);
            return;
        }
        if self.pending_pages == 0 {
            if now < self.due {
                return;
            }
            if self.address.is_some() {
                let next = display::view(status, button, now);
                self.due = next.due;
                self.wanted = self.sleep.lit(status, button, now);
                // The panel keeps its memory while off. Waking sends only what changed.
                if self.wanted {
                    self.pending_pages = next.changed_pages(self.frame.as_ref());
                    self.frame = Some(next);
                }
            }
        }
        {
            let mut io = io.lock().await;
            if io.bus.select(Some(7)).await.is_err() {
                self.offline(now);
                let _ = io.bus.select(None).await;
                return;
            }
        }
        let result = if let Some(address) = self.address {
            self.flush(io, address).await
        } else {
            // The Adafruit 938 defaults to 0x3d. Its address jumper selects 0x3c.
            for address in [0x3d, 0x3c] {
                if init(io, address).await.is_ok() {
                    self.address = Some(address);
                    break;
                }
                if io.lock().await.bus.select(Some(7)).await.is_err() {
                    break;
                }
            }
            if self.address.is_some() {
                Ok(())
            } else {
                Err(DisplayError::BusWriteError)
            }
        };
        let deselected = io.lock().await.bus.select(None).await.is_ok();
        if result.is_err() || !deselected {
            self.offline(now);
        }
    }

    async fn flush(&mut self, io: &SharedIo, address: u8) -> Result<(), DisplayError> {
        let mut transport = Transport { io, address };
        if self.pending_pages != 0 {
            let index = self.pending_pages.trailing_zeros() as u8;
            page(io, address, index, self.frame.as_ref().unwrap()).await?;
            self.pending_pages &= self.pending_pages - 1;
        } else if self.lit == self.wanted {
            // Detect an unplug on a static or dark screen without sending pixels.
            return CommandAsync::Noop.send(&mut transport).await;
        }
        // Finish waking before an animation can queue another frame.
        if self.pending_pages == 0 && self.lit != self.wanted {
            CommandAsync::DisplayOn(self.wanted)
                .send(&mut transport)
                .await?;
            self.lit = self.wanted;
        }
        Ok(())
    }

    fn offline(&mut self, now: u64) {
        self.address = None;
        self.pending_pages = 0;
        self.frame = None;
        self.lit = false;
        self.due = now + 5000;
    }
}

async fn init(io: &SharedIo, address: u8) -> Result<(), DisplayError> {
    let mut driver = Ssd1306Async::new(
        Transport { io, address },
        DisplaySize128x64,
        DisplayRotation::Rotate0,
    );
    driver.init_with_addr_mode(AddrMode::Horizontal).await?;
    driver.set_brightness(Brightness::DIM).await?;
    driver.set_display_on(false).await
}

async fn page(io: &SharedIo, address: u8, page: u8, view: &View) -> Result<(), DisplayError> {
    // Clip the draw to 1 SSD1306 page so flush sends at most 128 data bytes.
    let mut driver = Ssd1306Async::new(
        Transport { io, address },
        DisplaySize128x64,
        DisplayRotation::Rotate0,
    )
    .into_buffered_graphics_mode();
    driver.set_addr_mode(AddrMode::Horizontal).await?;
    display::draw_page(&mut driver, page, view)?;
    driver.flush().await
}

struct Transport<'a> {
    io: &'a SharedIo,
    address: u8,
}

impl Transport<'_> {
    async fn send(&mut self, control: u8, data: DataFormat<'_>) -> Result<(), DisplayError> {
        let DataFormat::U8(data) = data else {
            return Err(DisplayError::DataFormatNotImplemented);
        };
        let mut packet = [0; CHUNK + 1];
        packet[0] = control;
        for chunk in data.chunks(CHUNK) {
            packet[1..=chunk.len()].copy_from_slice(chunk);
            {
                let mut io = self.io.lock().await;
                let bus = &mut io.bus;
                bus.select(Some(7))
                    .await
                    .map_err(|_| DisplayError::BusWriteError)?;
                bus.write(self.address, &packet[..=chunk.len()])
                    .await
                    .map_err(|_| DisplayError::BusWriteError)?;
            }
            // Yield between chunks so a waiting port can use the bus.
            yield_now().await;
        }
        Ok(())
    }
}

impl AsyncWriteOnlyDataCommand for Transport<'_> {
    async fn send_commands(&mut self, data: DataFormat<'_>) -> Result<(), DisplayError> {
        self.send(0, data).await
    }

    async fn send_data(&mut self, data: DataFormat<'_>) -> Result<(), DisplayError> {
        self.send(0x40, data).await
    }
}
