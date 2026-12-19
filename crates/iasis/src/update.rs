//! Flash IasisOS through PICOBOOT. Verify the RP2354 chip ID and the internal USB port before
//! writing. A blank hub already in the ROM needs no reboot.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::CStr,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use iasis_api::FirmwareUpdate;
use iasis_protocol::Build;
use nusb::DeviceInfo;
use picoboot::{Picoboot, RebootType, UF2_RP2350_ARM_S_FAMILY_ID};
use picoboot_nusb::UsbDevice;

use crate::{hubs, inventory::Inventory};

/// The final 2 sectors are reserved for settings in the firmware linker script.
const FLASH: std::ops::Range<u32> = 0x1000_0000..0x1000_0000 + 2040 * 1024;
const PAGE: usize = 256;
const SECTOR: u32 = 4096;
const ENUMERATION: Duration = Duration::from_secs(15);

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
}

pub fn bundled() -> Option<&'static [u8]> {
    const IMAGE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/IasisOS.uf2"));
    (!IMAGE.is_empty()).then_some(IMAGE)
}

pub fn carried() -> Option<Build> {
    static CARRIED: std::sync::OnceLock<Option<Build>> = std::sync::OnceLock::new();
    *CARRIED.get_or_init(|| Image::parse(bundled()?).ok()?.build())
}

/// The bundled IasisOS comes from the same release as the agent.
fn release() -> [u16; 3] {
    [
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH"),
    ]
    .map(|part| part.parse().expect("a numeric release"))
}

fn release_text([major, minor, patch]: [u16; 3]) -> String {
    format!("{major}.{minor}.{patch}")
}

pub fn describe(firmware: [u16; 3], build: &Build) -> String {
    format!("{}+{build}", release_text(firmware))
}

/// Installed version and optional install offer for the desktop clients.
pub fn offer(
    firmware: [u16; 3],
    build: &Build,
    required: bool,
) -> (String, Option<FirmwareUpdate>) {
    compare(
        firmware,
        build,
        carried().map(|carried| (release(), carried)),
        required,
    )
}

// A protocol mismatch can require a downgrade. Same-release rebuilds need a build ID
// so the installed and offered versions are distinguishable.
fn compare(
    firmware: [u16; 3],
    build: &Build,
    bundled: Option<([u16; 3], Build)>,
    required: bool,
) -> (String, Option<FirmwareUpdate>) {
    let Some((release, carried)) = bundled else {
        return (describe(firmware, build), None);
    };
    let rebuilt = firmware == release && *build != carried;
    let installed = if rebuilt {
        describe(firmware, build)
    } else {
        release_text(firmware)
    };
    let offered = (required || rebuilt || release > firmware).then(|| FirmwareUpdate {
        version: if firmware == release {
            describe(release, &carried)
        } else {
            release_text(release)
        },
        required,
    });
    (installed, offered)
}

pub fn versions() -> String {
    let firmware = carried().map_or("missing or unreadable".into(), |build| {
        describe(release(), &build)
    });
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
        let mut sectors: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
        let mut pages = BTreeSet::new();
        let mut blocks = BTreeMap::new();
        let mut expected = None;
        for block in uf2.as_chunks::<BLOCK>().0 {
            ensure!(
                word(block, 0) == 0x0A32_4655
                    && word(block, 4) == 0x9E5D_5157
                    && word(block, 508) == 0x0AB1_6F30,
                "not a UF2 file"
            );
            let flags = word(block, 8);
            let family = (flags & 0x2000 != 0).then(|| word(block, 28));
            if family != Some(UF2_RP2350_ARM_S_FAMILY_ID) {
                continue;
            }
            let number = word(block, 20);
            let count = word(block, 24);
            ensure!(
                number < count && count == *expected.get_or_insert(count),
                "invalid UF2 block {number} of {count}"
            );
            if let Some(previous) = blocks.insert(number, block) {
                ensure!(
                    previous == block,
                    "conflicting copies of UF2 block {number}"
                );
                continue;
            }
            if flags & 1 != 0 {
                continue;
            }
            ensure!(
                flags & 0x1000 == 0,
                "a UF2 file container isn't a flash image"
            );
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
        ensure!(
            Some(blocks.len() as u32) == expected,
            "the RP2350 image is missing UF2 blocks"
        );
        let mut runs: Vec<(u32, Vec<u8>)> = Vec::new();
        for (sector, bytes) in sectors {
            match runs.last_mut() {
                Some((start, run)) if *start + run.len() as u32 == sector => {
                    run.extend_from_slice(&bytes);
                }
                _ => runs.push((sector, bytes)),
            }
        }
        let image = Self { runs };
        ensure!(
            image.program_name() == Some(c"IasisOS"),
            "The UF2 program is not IasisOS for the Iasis mainboard"
        );
        Ok(image)
    }

    // Keep the ROM's image definition erased until the rest of IasisOS is in place.
    // program_name requires a full first sector at FLASH.start.
    fn writes(&self) -> impl Iterator<Item = (u32, &[u8])> {
        let (boot, body) = self.runs[0].1.split_at(SECTOR as usize);
        let rest = self.runs[1..]
            .iter()
            .map(|(start, bytes)| (*start, bytes.as_slice()));
        (!body.is_empty())
            .then_some((FLASH.start + SECTOR, body))
            .into_iter()
            .chain(rest)
            .chain([(FLASH.start, boot)])
    }

    /// Resolve a flash address referenced by Pico binary information.
    fn at(&self, address: u32) -> Option<&[u8]> {
        let index = self.runs.partition_point(|(start, _)| *start <= address);
        let (start, bytes) = self.runs.get(index.checked_sub(1)?)?;
        bytes.get((address - start) as usize..)
    }

    fn program_name(&self) -> Option<&CStr> {
        // picotool's binary-info header points to a table of entry addresses.
        let header = self
            .at(FLASH.start)?
            .get(..4096)?
            .windows(20)
            .step_by(4)
            .find(|header| word(header, 0) == 0x7188_ebf2 && word(header, 16) == 0xe71a_a390)?;
        let start = word(header, 4);
        let length = word(header, 8).checked_sub(start)? as usize;
        let pointers = self.at(start)?.get(..length)?;
        let (pointers, tail) = pointers.as_chunks::<4>();
        if !tail.is_empty() {
            return None;
        }
        for pointer in pointers {
            let entry = self.at(u32::from_le_bytes(*pointer))?.get(..12)?;
            // ID-and-string entry (6), Raspberry Pi tag ("RP"), program name ID.
            if word(entry, 0) == 0x5052_0006 && word(entry, 4) == 0x0203_1c86 {
                return CStr::from_bytes_until_nul(self.at(word(entry, 8))?).ok();
            }
        }
        None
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
    let bootloader = arrival(inventory, |devices| rom(devices, serial))
        .context("The hub didn't appear in USB bootloader mode")?;
    let previous = bootloader.id();
    pollster::block_on(flash(bootloader, image))?;
    arrival(inventory, |devices| {
        if !hubs(devices.to_vec(), Some(serial)).is_empty() {
            return Some(Ok(()));
        }
        // The inventory may still list the bootloader we just rebooted.
        let returned = rom(devices, serial)?;
        (returned.id() != previous).then(|| {
            Err(anyhow::anyhow!("The hub returned to the bootloader. Check that this IasisOS supports the hub's hardware."))
        })
    })
    .context("The hub didn't reconnect after writing IasisOS")?
}

fn sectors(start: u32, bytes: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    bytes
        .chunks(SECTOR as usize)
        .enumerate()
        .map(move |(i, sector)| (start + i as u32 * SECTOR, sector))
}

async fn flash(rom: DeviceInfo, image: &Image) -> Result<()> {
    let mut device = Picoboot::new(UsbDevice::new(rom).await?)?;
    for (address, bytes) in &image.runs {
        device.flash_erase(*address, bytes.len() as u32).await?;
    }
    for (address, bytes) in image.writes() {
        device.flash_write(address, bytes).await?;
        // Verify each run before writing the boot sector. WinUSB limits bulk IN transfers.
        for (address, sector) in sectors(address, bytes) {
            let written = device
                .flash_read(address, sector.len() as u32)
                .await
                .with_context(|| format!("reading flash at {address:#010x}"))?;
            ensure!(
                written == sector,
                "flash at {address:#010x} does not hold what was written"
            );
        }
    }
    device
        .reboot(RebootType::Normal, Duration::from_millis(100))
        .await?;
    Ok(())
}

/// The named RP2354 in USB boot mode on the hub's internal management port.
pub fn rom(devices: &[DeviceInfo], serial: u64) -> Option<DeviceInfo> {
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
    use picoboot::UF2_RP2350_ARM_S_FAMILY_ID as RP2350_ARM_S;

    fn block(flags: u32, address: u32, family: u32, fill: u8) -> Vec<u8> {
        let mut block = vec![0; 512];
        for (at, word) in [
            (0, 0x0A32_4655),
            (4, 0x9E5D_5157),
            (8, flags),
            (12, address),
            (16, PAGE as u32),
            (24, 1),
            (28, family),
            (508, 0x0AB1_6F30),
        ] {
            block[at..at + 4].copy_from_slice(&u32::to_le_bytes(word));
        }
        block[32..32 + PAGE].fill(fill);
        block
    }

    fn numbered(mut block: Vec<u8>, number: u32, count: u32) -> Vec<u8> {
        block[20..24].copy_from_slice(&number.to_le_bytes());
        block[24..28].copy_from_slice(&count.to_le_bytes());
        block
    }

    fn application(fill: u8) -> Vec<u8> {
        let mut block = block(0x2000, FLASH.start, RP2350_ARM_S, fill);
        let page = &mut block[32..32 + PAGE];
        for (at, value) in [
            (16, 0x7188_ebf2),
            (20, FLASH.start + 48),
            (24, FLASH.start + 52),
            (32, 0xe71a_a390),
            (48, FLASH.start + 64),
            (64, 0x5052_0006),
            (68, 0x0203_1c86),
            (72, FLASH.start + 80),
        ] {
            page[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        page[80..88].copy_from_slice(b"IasisOS\0");
        block
    }

    #[test]
    fn only_the_declared_program_name_identifies_an_iasis_image() {
        let mut other = application(0);
        let page = &mut other[32..32 + PAGE];
        page[80..88].copy_from_slice(b"Example\0");
        page[96..104].copy_from_slice(b"IasisOS\0");
        assert!(Image::parse(&other).is_err());

        for at in [16, 20, 24, 32, 48, 64, 68, 72] {
            let mut broken = application(0);
            broken[32 + at..36 + at].fill(0xff);
            assert!(Image::parse(&broken).is_err(), "metadata offset {at}");
        }
        assert!(Image::parse(&application(0)).is_ok());
    }

    #[test]
    fn an_image_is_the_arm_pages_of_application_flash() {
        let uf2 = [
            // picotool's erratum block, in another family.
            numbered(block(0x2000, 0x10ff_ff00, 0xe48b_ff57, 0xee), 0, 2),
            numbered(block(0x2000, 0x1000_0100, RP2350_ARM_S, 2), 1, 3),
            numbered(application(1), 0, 3),
            numbered(block(0x2000, 0x1000_1f00, RP2350_ARM_S, 3), 2, 3),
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
    fn the_boot_sector_is_written_last_even_with_gaps() {
        let start = FLASH.start;
        let size = SECTOR as usize;
        let mut image = Image::parse(&application(1)).unwrap();
        assert!(image.writes().eq([(start, image.runs[0].1.as_slice())]));

        image.runs[0].1.extend(vec![2; 2 * size]);
        image.runs.push((start + 4 * SECTOR, vec![3; size]));
        assert!(image.writes().eq([
            (start + SECTOR, &image.runs[0].1[size..]),
            (start + 4 * SECTOR, image.runs[1].1.as_slice()),
            (start, &image.runs[0].1[..size]),
        ]));
    }

    #[test]
    fn verification_reads_each_sector_at_its_flash_address() {
        let start = FLASH.start;
        let sectors = 68;
        let next = start + (sectors + 1) * SECTOR;
        let bytes: Vec<_> = (0..sectors)
            .flat_map(|i| std::iter::repeat_n(i as u8, SECTOR as usize))
            .collect();
        let image = Image {
            runs: vec![(start, bytes), (next, vec![0xff; SECTOR as usize])],
        };
        let mut reads = image
            .runs
            .iter()
            .flat_map(|(start, bytes)| super::sectors(*start, bytes));
        for i in 0..sectors {
            let (address, sector) = reads.next().unwrap();
            assert_eq!(address, start + i * SECTOR);
            assert_eq!(sector.len(), SECTOR as usize);
            assert!(sector.iter().all(|&b| b == i as u8));
        }
        assert_eq!(reads.next(), Some((next, &[0xff; SECTOR as usize][..])));
        assert_eq!(reads.next(), None);
    }

    #[test]
    fn an_image_names_its_build() {
        let mut uf2 = application(0);
        let note = b"\x04\0\0\0\x14\0\0\0\x03\0\0\0GNU\0";
        uf2[132..148].copy_from_slice(note);
        uf2[148..168].fill(0xcb);
        let build = Image::parse(&uf2).unwrap().build().unwrap();
        assert_eq!(build, Build([0xcb; 20]));
        assert_eq!(Image::parse(&application(0)).unwrap().build(), None);
    }

    #[test]
    fn the_build_id_shows_only_where_the_release_cannot_tell_images_apart() {
        let (hub, bundle) = (Build([0xaa; 20]), Build([0xbb; 20]));
        let bundled = Some(([0, 2, 0], bundle));
        let shown = |firmware, build: &Build, required| {
            let (installed, offer) = compare(firmware, build, bundled, required);
            (
                installed,
                offer.map(|offer| (offer.version, offer.required)),
            )
        };
        assert_eq!(shown([0, 2, 0], &bundle, false), ("0.2.0".into(), None));
        assert_eq!(
            shown([0, 1, 0], &hub, false),
            ("0.1.0".into(), Some(("0.2.0".into(), false)))
        );
        assert_eq!(
            shown([0, 2, 0], &hub, false),
            (
                "0.2.0+aaaaaaaa".into(),
                Some(("0.2.0+bbbbbbbb".into(), false))
            )
        );
        assert_eq!(shown([0, 3, 0], &hub, false), ("0.3.0".into(), None));
        assert_eq!(
            shown([0, 3, 0], &hub, true),
            ("0.3.0".into(), Some(("0.2.0".into(), true)))
        );
        assert_eq!(
            compare([0, 2, 0], &hub, None, false),
            ("0.2.0+aaaaaaaa".into(), None)
        );
    }

    #[test]
    fn an_image_may_not_reach_the_settings() {
        let settings = FLASH.end;
        for uf2 in [
            block(0x2000, settings, RP2350_ARM_S, 0),
            block(0x2000, 0x1000_0080, RP2350_ARM_S, 0),
            [
                numbered(block(0x2000, 0x1000_0000, RP2350_ARM_S, 0), 0, 2),
                numbered(block(0x2000, 0x1000_0000, RP2350_ARM_S, 0), 1, 2),
            ]
            .concat(),
            block(0x2000, 0x1000_0000, 0xe48b_ff57, 0),
            vec![0; 512],
        ] {
            assert!(Image::parse(&uf2).is_err());
        }
    }

    #[test]
    fn every_declared_block_must_arrive_intact() {
        let first = numbered(application(1), 0, 2);
        let last = numbered(
            block(0x2000, FLASH.start + PAGE as u32, RP2350_ARM_S, 2),
            1,
            2,
        );
        assert!(Image::parse(&first).is_err());
        assert!(Image::parse(&[first.clone(), first.clone()].concat()).is_err());
        assert!(Image::parse(&[last.clone(), first.clone(), last.clone()].concat()).is_ok());
        for invalid in [
            numbered(last.clone(), 0, 2),
            numbered(last.clone(), 2, 2),
            numbered(last.clone(), 1, 3),
        ] {
            assert!(Image::parse(&[first.clone(), invalid].concat()).is_err());
        }
    }
}
