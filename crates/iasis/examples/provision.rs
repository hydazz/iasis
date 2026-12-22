//! Factory tool. The installed host tools and IasisOS never program OTP.

use anyhow::{Context, Result, bail, ensure};
use clap::Parser;
use iasis_firmware::hardware;
use iasis_protocol::HardwareId;
use picoboot::{Connection, Picoboot};
use picoboot_nusb::UsbDevice;

const ROW: u16 = HardwareId::OTP_ROW;

/// Inspect the hardware ID rows of an Iasis hub already in USB boot mode.
#[derive(Parser)]
struct Args {
    /// The RP2354's 16-digit hexadecimal USB serial number.
    #[arg(value_parser = iasis::parse_serial)]
    serial: u64,
    /// Permanently program this hardware version or finish a matching interrupted write.
    #[arg(long, value_name = "VERSION", value_parser = version)]
    write: Option<HardwareId>,
}

fn version(value: &str) -> Result<HardwareId, String> {
    hardware::SUPPORTED
        .map(|hardware| hardware.id)
        .into_iter()
        .find(|id| id.to_string() == value)
        .ok_or_else(|| format!("unsupported hardware version {value:?}"))
}

// RP2350 boot ROM otp_ecc_parity_table. A blank row never needs inversion.
// Corrected reads alone could hide an incompletely programmed row.
fn encoded(value: u16) -> u32 {
    let mut raw = u32::from(value);
    let masks = [0xad5b, 0x366d, 0xc78e, 0x07f0, 0xf800, 0x1fffff];
    for (bit, mask) in masks.into_iter().enumerate() {
        raw |= ((raw & mask).count_ones() & 1) << (16 + bit);
    }
    raw
}

#[derive(Debug, Eq, PartialEq)]
enum Record {
    Blank,
    Started(HardwareId),
    Complete(HardwareId),
}

impl Record {
    fn parse(raw: &[u32], ecc: &[u16]) -> Result<Self> {
        let &[id, check] = ecc else {
            bail!("short OTP read")
        };
        ensure!(
            raw == [encoded(id), encoded(check)],
            "raw OTP differs from its ECC encoding"
        );
        match [id, check] {
            [0, 0] => Ok(Self::Blank),
            [id, 0] if id != u16::MAX => Ok(Self::Started(HardwareId(id))),
            pair => HardwareId::from_otp(pair)
                .map(Self::Complete)
                .context("invalid hardware ID record"),
        }
    }

    /// Only rows after the verified prefix can be written.
    fn verified(&self, requested: HardwareId) -> Result<usize> {
        match *self {
            Self::Blank => Ok(0),
            Self::Started(id) if id == requested => Ok(1),
            Self::Complete(id) if id == requested => Ok(2),
            _ => bail!("OTP already holds a different hardware ID"),
        }
    }
}

async fn inspect(rom: &mut Connection) -> Result<Record> {
    let raw = rom.otp_read_raw(ROW, 2).await?;
    let ecc = rom.otp_read_ecc(ROW, 2).await?;
    println!(
        "Rows {ROW:#05x}-{:#05x}  raw {raw:06x?}  ECC {ecc:04x?}",
        ROW + 1
    );
    let record = Record::parse(&raw, &ecc)?;
    match record {
        Record::Blank => println!("Unprovisioned"),
        Record::Started(id) => println!("Incomplete hardware ID {id}"),
        Record::Complete(id) => println!("Verified hardware ID {id}"),
    }
    Ok(record)
}

async fn run(args: Args) -> Result<()> {
    let devices = nusb::list_devices().await?.collect::<Vec<_>>();
    let device = iasis::update::rom(&devices, args.serial)
        .context("no matching Iasis bootloader on the internal management port")?;
    println!("Hub {:016X}", args.serial);
    let mut device = Picoboot::new(UsbDevice::new(device).await?)?;
    let rom = device.connect().await?;
    let record = inspect(rom).await?;
    let Some(id) = args.write else { return Ok(()) };
    let start = record.verified(id)?;
    for (index, word) in hardware::words(id).into_iter().enumerate().skip(start) {
        let row = ROW + index as u16;
        println!("Programming {id}, row {row:#05x}");
        rom.otp_write_ecc(row, &[word])
            .await
            .context("write outcome uncertain, reconnect and inspect OTP")?;
        ensure!(
            inspect(rom).await?.verified(id)? == index + 1,
            "OTP verification failed"
        );
    }
    Ok(())
}

fn main() -> Result<()> {
    pollster::block_on(run(Args::parse()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_blank_suffix_of_the_requested_record_is_writable() {
        let id = HardwareId::V1_0_0;
        let blank = Record::parse(&[0, 0], &[0, 0]).unwrap();
        let started = Record::parse(&[0x230001, 0], &[1, 0]).unwrap();
        let done = Record::parse(&[0x230001, 0x3dfffe], &[1, 0xfffe]).unwrap();
        assert_eq!(blank.verified(id).unwrap(), 0);
        assert_eq!(started.verified(id).unwrap(), 1);
        assert_eq!(done.verified(id).unwrap(), 2);
        for record in [started, done] {
            assert!(record.verified(HardwareId(2)).is_err());
        }
        assert!(Record::parse(&[0x230000, 0], &[1, 0]).is_err());
        assert!(Record::parse(&[0, 1], &[0, 0]).is_err());
        assert!(Record::parse(&[0, 0x3dfffe], &[0, 0xfffe]).is_err());
        assert!(Record::parse(&[0x230001, 0x230001], &[1, 1]).is_err());
    }
}
