//! Flash IasisOS through PICOBOOT. Verify the RP2354 chip ID and the internal USB port before
//! writing. A blank hub already in the ROM needs no reboot.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use iasis_protocol::Build;
use nusb::DeviceInfo;
use picoboot::{Picoboot, RebootType};
use picoboot_nusb::UsbDevice;

use crate::{hubs, inventory::Inventory};

/// The final 2 sectors are reserved for settings in the firmware linker script.
const FLASH: std::ops::Range<u32> = 0x1000_0000..0x1000_0000 + 2040 * 1024;
const PAGE: usize = 256;
const SECTOR: u32 = 4096;
/// RP2350 Arm Secure UF2 family.
const RP2350_ARM_S: u32 = 0xe48b_ff59;

const ENUMERATION: Duration = Duration::from_secs(15);

pub fn bundled() -> Option<&'static [u8]> {
    const IMAGE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/IasisOS.uf2"));
    (!IMAGE.is_empty()).then_some(IMAGE)
}

pub fn carried() -> Option<Build> {
    static CARRIED: std::sync::OnceLock<Option<Build>> = std::sync::OnceLock::new();
    *CARRIED.get_or_init(|| Image::parse(bundled()?).ok()?.build())
}

/// Display the release and abbreviated build ID, e.g. `0.1.0+cb5e300e`.
pub fn describe(firmware: [u16; 3], build: &Build) -> String {
    let [major, minor, patch] = firmware;
    format!("{major}.{minor}.{patch}+{build}")
}

pub fn carried_text(build: &Build) -> String {
    format!("{}+{build}", env!("CARGO_PKG_VERSION"))
}

/// This agent's version and its bundled firmware's, for the log and reports.
pub(crate) fn versions() -> String {
    let firmware = carried().map_or("missing or unreadable".into(), |build| carried_text(&build));
    format!(
        "Iasis {}, bundled IasisOS {firmware}",
        env!("CARGO_PKG_VERSION")
    )
}

/// Erase and write whole sectors. Missing pages within a sector stay erased.
pub struct Image {
    runs: Vec<(u32, Vec<u8>)>,
}

impl Image {
    /// Accept full application pages from the RP2350 Arm Secure family. Ignore other
    /// families, including picotool's leading erratum block.
    pub fn parse(uf2: &[u8]) -> Result<Self> {
        const BLOCK: usize = 512;
        ensure!(
            !uf2.is_empty() && uf2.len().is_multiple_of(BLOCK),
            "not a UF2 file"
        );
        let word = |block: &[u8], at: usize| {
            u32::from_le_bytes(block[at..at + 4].try_into().expect("four bytes"))
        };
        let mut sectors: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
        let mut pages = BTreeSet::new();
        for block in uf2.as_chunks::<BLOCK>().0 {
            ensure!(
                word(block, 0) == 0x0A32_4655
                    && word(block, 4) == 0x9E5D_5157
                    && word(block, 508) == 0x0AB1_6F30,
                "not a UF2 file"
            );
            let flags = word(block, 8);
            let family = (flags & 0x2000 != 0).then(|| word(block, 28));
            if flags & 1 != 0 || family != Some(RP2350_ARM_S) {
                continue;
            }
            let address = word(block, 12);
            ensure!(
                word(block, 16) as usize == PAGE
                    && address.is_multiple_of(PAGE as u32)
                    && FLASH.contains(&address),
                "the image has an invalid block at {address:#010x}"
            );
            ensure!(
                pages.insert(address),
                "the image writes {address:#010x} twice"
            );
            let sector = address - address % SECTOR;
            let offset = (address - sector) as usize;
            sectors
                .entry(sector)
                .or_insert_with(|| vec![0xff; SECTOR as usize])[offset..offset + PAGE]
                .copy_from_slice(&block[32..32 + PAGE]);
        }
        ensure!(!sectors.is_empty(), "The UF2 file contains no RP2350 image");
        let mut runs: Vec<(u32, Vec<u8>)> = Vec::new();
        for (sector, bytes) in sectors {
            match runs.last_mut() {
                Some((start, run)) if *start + run.len() as u32 == sector => {
                    run.extend_from_slice(&bytes);
                }
                _ => runs.push((sector, bytes)),
            }
        }
        Ok(Self { runs })
    }

    pub fn build(&self) -> Option<Build> {
        const NOTE: &[u8] = b"\x04\0\0\0\x14\0\0\0\x03\0\0\0GNU\0";
        self.runs.iter().find_map(|(_, bytes)| {
            let offset = bytes
                .windows(NOTE.len())
                .position(|window| window == NOTE)?
                + NOTE.len();
            Some(Build(bytes.get(offset..offset + 20)?.try_into().ok()?))
        })
    }
}

/// Flash the hub identified by serial and wait for IasisOS to reappear. The target ports lose
/// power.
pub fn write(serial: u64, image: &Image, inventory: &Inventory) -> Result<()> {
    let _awake = crate::awake::hold(&format!("Updating IasisOS on {serial:016x}"));
    let rom = arrival(inventory, |devices| rom(devices, serial))
        .context("The hub didn't appear in USB bootloader mode")?;
    pollster::block_on(flash(rom, image))?;
    arrival(inventory, |devices| {
        hubs(devices.to_vec(), Some(serial)).pop()
    })
    .context("The hub didn't reconnect after writing IasisOS")?;
    Ok(())
}

async fn flash(rom: DeviceInfo, image: &Image) -> Result<()> {
    let mut device = Picoboot::new(UsbDevice::new(rom).await?)?;
    for (address, bytes) in &image.runs {
        device.flash_erase_and_write(*address, bytes).await?;
    }
    for (address, bytes) in &image.runs {
        let written = device.flash_read(*address, bytes.len() as u32).await?;
        ensure!(
            written == *bytes,
            "flash at {address:#010x} does not hold what was written"
        );
    }
    device
        .reboot(RebootType::Normal, Duration::from_millis(100))
        .await?;
    Ok(())
}

fn rom(devices: &[DeviceInfo], serial: u64) -> Option<DeviceInfo> {
    let chip = format!("{serial:016x}");
    devices
        .iter()
        .find(|device| {
            (device.vendor_id(), device.product_id()) == (0x2e8a, 0x000f)
                && device
                    .serial_number()
                    .is_some_and(|id| id.eq_ignore_ascii_case(&chip))
                && on_management_port(device, devices)
        })
        .cloned()
}

fn on_management_port(device: &DeviceInfo, devices: &[DeviceInfo]) -> bool {
    let Some((&6, hub)) = device.port_chain().split_last() else {
        return false;
    };
    devices.iter().any(|parent| {
        parent.bus_id() == device.bus_id()
            && parent.port_chain() == hub
            && (parent.vendor_id(), parent.product_id()) == (0x0424, 0x4206)
    })
}

fn arrival<T>(inventory: &Inventory, find: impl Fn(&[DeviceInfo]) -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + ENUMERATION;
    let changes = inventory.changes();
    loop {
        let seen = changes.count();
        if let Some(found) = find(&inventory.devices()) {
            return Some(found);
        }
        if Instant::now() >= deadline {
            return None;
        }
        changes.wait(seen, Some(deadline));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(flags: u32, address: u32, family: u32, fill: u8) -> Vec<u8> {
        let mut block = vec![0; 512];
        for (at, word) in [
            (0, 0x0A32_4655),
            (4, 0x9E5D_5157),
            (8, flags),
            (12, address),
            (16, PAGE as u32),
            (28, family),
            (508, 0x0AB1_6F30),
        ] {
            block[at..at + 4].copy_from_slice(&u32::to_le_bytes(word));
        }
        block[32..32 + PAGE].fill(fill);
        block
    }

    #[test]
    fn an_image_is_the_arm_pages_of_application_flash() {
        let uf2 = [
            // picotool's erratum block, in another family.
            block(0x2000, 0x10ff_ff00, 0xe48b_ff57, 0xee),
            block(0x2000, 0x1000_0100, RP2350_ARM_S, 2),
            block(0x2000, 0x1000_0000, RP2350_ARM_S, 1),
            block(0x2000, 0x1000_1f00, RP2350_ARM_S, 3),
        ]
        .concat();
        let image = Image::parse(&uf2).unwrap();
        let runs: Vec<_> = image
            .runs
            .iter()
            .map(|(address, bytes)| (*address, bytes.len(), bytes[0], bytes[bytes.len() - 1]))
            .collect();
        assert_eq!(runs, [(0x1000_0000, 2 * SECTOR as usize, 1, 3)]);
        let first = &image.runs[0].1;
        assert_eq!(first[PAGE * 2], 0xff);
        assert_eq!(first[SECTOR as usize], 0xff);
        assert_eq!(first[SECTOR as usize + 0xf00], 3);
    }

    #[test]
    fn an_image_names_its_build() {
        let mut uf2 = block(0x2000, 0x1000_0000, RP2350_ARM_S, 0);
        let note = b"\x04\0\0\0\x14\0\0\0\x03\0\0\0GNU\0";
        uf2[132..148].copy_from_slice(note);
        uf2[148..168].fill(0xcb);
        let build = Image::parse(&uf2).unwrap().build().unwrap();
        assert_eq!(build, Build([0xcb; 20]));
        assert_eq!(describe([0, 1, 0], &build), "0.1.0+cbcbcbcb");
        assert_eq!(
            Image::parse(&block(0x2000, 0x1000_0000, RP2350_ARM_S, 0))
                .unwrap()
                .build(),
            None
        );
    }

    #[test]
    fn an_image_may_not_reach_the_settings() {
        let settings = FLASH.end;
        for uf2 in [
            block(0x2000, settings, RP2350_ARM_S, 0),
            block(0x2000, 0x1000_0080, RP2350_ARM_S, 0),
            [
                block(0x2000, 0x1000_0000, RP2350_ARM_S, 0),
                block(0x2000, 0x1000_0000, RP2350_ARM_S, 0),
            ]
            .concat(),
            block(0x2000, 0x1000_0000, 0xe48b_ff57, 0),
            vec![0; 512],
        ] {
            assert!(Image::parse(&uf2).is_err());
        }
    }
}
