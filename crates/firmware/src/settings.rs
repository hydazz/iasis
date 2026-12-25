//! Persistent hub settings in the last 16 flash sectors, and presets in the 16 before them.

use embedded_storage::nor_flash::NorFlash;
use iasis_protocol::{
    BRIGHTNESS_MAX, BRIGHTNESS_MIN, PowerPolicy, PresetChange, Presets, Setting, Settings,
};
use serde::{Serialize, de::DeserializeOwned};

const CRC: crc::Crc<u32> = crc::Crc::<u32>::new(&crc::CRC_32_ISCSI);

fn settings_valid(settings: &Settings) -> bool {
    (BRIGHTNESS_MIN..=BRIGHTNESS_MAX).contains(&settings.brightness)
}

fn presets_valid(presets: &Presets) -> bool {
    let policies =
        |preset: &iasis_protocol::Preset| preset.policies.into_iter().all(PowerPolicy::valid);
    presets.slots.iter().flatten().all(policies)
        && presets.boot.is_none_or(|slot| {
            presets.at_boot().is_some() && usize::from(slot) < presets.slots.len()
        })
}

/// Sectors in each log. Erasing one stalls the processor for tens of milliseconds, so it waits
/// for idle ports. The others take every change made until then.
const SECTORS: usize = 16;

/// The latest complete record of a value. Records fill one sector, then the next with room.
struct Log<T, const RECORD: usize> {
    magic: [u8; 4],
    valid: fn(&T) -> bool,
    base: u32,
    used: [usize; SECTORS],
    latest_sector: usize,
    sequence: u32,
    value: T,
}

impl<T, const RECORD: usize> Log<T, RECORD>
where
    T: Copy + Default + PartialEq + Serialize + DeserializeOwned,
{
    const BLANK: [u8; RECORD] = [0xff; RECORD];

    fn encode(&self, sequence: u32, value: T) -> [u8; RECORD] {
        let mut data = Self::BLANK;
        data[..4].copy_from_slice(&self.magic);
        postcard::to_slice_crc32(&(sequence, value), &mut data[4..], CRC.digest()).unwrap();
        data
    }

    fn decode(&self, data: &[u8; RECORD]) -> Option<(u32, T)> {
        if data[..4] != self.magic {
            return None;
        }
        let ((sequence, value), _) =
            postcard::take_from_bytes_crc32::<(u32, T)>(&data[4..], CRC.digest()).ok()?;
        (self.valid)(&value).then_some((sequence, value))
    }

    fn open<F: NorFlash>(
        flash: &mut F,
        base: u32,
        magic: [u8; 4],
        valid: fn(&T) -> bool,
    ) -> Result<Self, F::Error> {
        let mut log = Self {
            magic,
            valid,
            base,
            used: [0; SECTORS],
            latest_sector: 0,
            sequence: 0,
            value: T::default(),
        };
        let mut latest = None;
        for sector in 0..SECTORS {
            for slot in 0..F::ERASE_SIZE / RECORD {
                let mut data = Self::BLANK;
                flash.read(
                    base + (sector * F::ERASE_SIZE + slot * RECORD) as u32,
                    &mut data,
                )?;
                if data == Self::BLANK {
                    continue;
                }
                log.used[sector] = slot + 1;
                if let Some((seq, value)) = log.decode(&data)
                    && latest.is_none_or(|(old, _, _)| (seq.wrapping_sub(old) as i32) > 0)
                {
                    latest = Some((seq, sector, value));
                }
            }
        }
        if let Some((sequence, sector, value)) = latest {
            (log.sequence, log.latest_sector, log.value) = (sequence, sector, value);
        }
        Ok(log)
    }

    /// Erase 1 sector the latest record has left, if any.
    fn reclaim<F: NorFlash>(&mut self, flash: &mut F) -> Result<bool, F::Error> {
        let stale = |sector: &usize| *sector != self.latest_sector && self.used[*sector] > 0;
        let Some(stale) = (0..SECTORS).find(stale) else {
            return Ok(false);
        };
        let from = self.base + (stale * F::ERASE_SIZE) as u32;
        flash.erase(from, from + F::ERASE_SIZE as u32)?;
        self.used[stale] = 0;
        Ok(true)
    }

    fn save<F: NorFlash>(&mut self, flash: &mut F, value: T) -> bool {
        if value == self.value {
            return true;
        }
        let slots = F::ERASE_SIZE / RECORD;
        let Some(sector) = (0..SECTORS)
            .map(|step| (self.latest_sector + step) % SECTORS)
            .find(|&sector| self.used[sector] < slots)
        else {
            return false;
        };
        let address = self.base + (sector * F::ERASE_SIZE + self.used[sector] * RECORD) as u32;
        let sequence = self.sequence.wrapping_add(1);
        let bytes = self.encode(sequence, value);
        // A failed program can leave a partially written slot.
        self.used[sector] += 1;
        let mut check = Self::BLANK;
        if flash.write(address, &bytes).is_err()
            || flash.read(address, &mut check).is_err()
            || check != bytes
        {
            return false;
        }
        self.latest_sector = sector;
        self.sequence = sequence;
        self.value = value;
        true
    }
}

pub struct Store<F> {
    flash: F,
    settings: Log<Settings, 128>,
    presets: Log<Presets, 256>,
}

impl<F: NorFlash> Store<F> {
    pub fn open(mut flash: F) -> Result<Self, F::Error> {
        let sectors = |count: usize| (flash.capacity() - count * F::ERASE_SIZE) as u32;
        let (settings, presets) = (sectors(SECTORS), sectors(2 * SECTORS));
        Ok(Self {
            settings: Log::open(&mut flash, settings, *b"ISB3", settings_valid)?,
            presets: Log::open(&mut flash, presets, *b"ISP1", presets_valid)?,
            flash,
        })
    }

    pub fn settings(&self) -> Settings {
        self.settings.value
    }

    pub fn presets(&self) -> Presets {
        self.presets.value
    }

    /// Erase 1 sector the latest records have left, and report whether there was one. Call it
    /// only while ports are idle.
    pub fn reclaim(&mut self) -> Result<bool, F::Error> {
        Ok(self.settings.reclaim(&mut self.flash)? || self.presets.reclaim(&mut self.flash)?)
    }

    /// A successful save survives reset.
    pub fn save(&mut self, change: Setting) -> bool {
        let mut settings = self.settings.value;
        match change {
            Setting::Name(name) => settings.name = name,
            Setting::PortLabel(port, label) => settings.port_labels[port.index()] = label,
            Setting::Brightness(percent) => settings.brightness = percent,
        }
        settings_valid(&settings) && self.settings.save(&mut self.flash, settings)
    }

    /// As durable as a setting.
    pub fn change_presets(&mut self, change: PresetChange) -> bool {
        let changed = self.presets.value.changed(change);
        changed.is_some_and(|presets| self.presets.save(&mut self.flash, presets))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_storage::nor_flash::{ErrorType, NorFlashErrorKind, ReadNorFlash};
    use iasis_protocol::{Label, PORT_COUNT, Setpoint};

    const RECORD: usize = 128;
    const SECTOR: usize = 2 * RECORD;
    /// The first sector stands for the firmware, which the store must leave alone.
    const FLASH: usize = (1 + 2 * SECTORS) * SECTOR;

    #[derive(Clone)]
    struct Flash {
        data: [u8; FLASH],
        write_limit: usize,
    }

    impl Default for Flash {
        fn default() -> Self {
            let mut data = [0xff; FLASH];
            data[..SECTOR].fill(0x5a);
            Self {
                data,
                write_limit: SECTOR,
            }
        }
    }

    impl ErrorType for Flash {
        type Error = NorFlashErrorKind;
    }

    impl ReadNorFlash for Flash {
        const READ_SIZE: usize = 1;

        fn read(&mut self, offset: u32, data: &mut [u8]) -> Result<(), Self::Error> {
            let start = offset as usize;
            data.copy_from_slice(&self.data[start..start + data.len()]);
            Ok(())
        }

        fn capacity(&self) -> usize {
            self.data.len()
        }
    }

    impl NorFlash for Flash {
        const ERASE_SIZE: usize = SECTOR;
        const WRITE_SIZE: usize = 1;

        fn erase(&mut self, from: u32, to: u32) -> Result<(), Self::Error> {
            assert!(from as usize >= SECTOR);
            self.data[from as usize..to as usize].fill(0xff);
            Ok(())
        }

        fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Self::Error> {
            let start = offset as usize;
            assert!(start >= SECTOR);
            for (old, new) in self.data[start..]
                .iter_mut()
                .zip(data)
                .take(self.write_limit)
            {
                assert_eq!(*old, 0xff, "programmed a nonblank slot");
                *old &= *new;
            }
            Ok(())
        }
    }

    #[test]
    fn a_record_keeps_its_layout() {
        let mut settings = Settings {
            name: Label::new("Desk").unwrap(),
            brightness: 50,
            ..Settings::default()
        };
        settings.port_labels[1] = Label::new("Mac").unwrap();
        let log = Store::open(Flash::default()).unwrap().settings;
        let mut expected = [0xff; RECORD];
        expected[..23].copy_from_slice(&[
            b'I', b'S', b'B', b'3', 1, 4, b'D', b'e', b's', b'k', 0, 3, b'M', b'a', b'c', 0, 0, 0,
            50, 0x80, 0x7a, 0xed, 0xeb,
        ]);
        assert_eq!(log.encode(1, settings), expected);
        assert_eq!(log.decode(&expected), Some((1, settings)));
        expected[7] ^= 1;
        assert_eq!(log.decode(&expected), None);
    }

    #[test]
    fn each_change_is_durable_or_rejected_and_collection_preserves_the_latest() {
        let mut store = Store::open(Flash::default()).unwrap();
        let name = Label::new("Desk A").unwrap();
        assert_eq!(store.settings(), Settings::default());
        assert!(store.save(Setting::Name(name)));
        assert!(!store.save(Setting::Brightness(0)));
        assert!(store.save(Setting::Name(name)));
        assert_eq!(store.settings.used[..2], [1, 0]);
        // Without an erase, every sector fills before a save is refused.
        let slots = (SECTORS * SECTOR / RECORD) as u8;
        for percent in 11..10 + slots {
            assert!(store.save(Setting::Brightness(percent)));
        }
        let expected = Settings {
            name,
            brightness: 9 + slots,
            ..Settings::default()
        };
        assert!(!store.save(Setting::Brightness(10 + slots)));
        assert_eq!(store.settings(), expected);
        let mut reboot = Store::open(store.flash).unwrap();
        assert_eq!(reboot.settings(), expected);
        // 1 erase makes room. More saves than there are slots go round every sector.
        for percent in 10 + slots..=100 {
            reboot.reclaim().unwrap();
            assert!(reboot.save(Setting::Brightness(percent)));
        }
        while reboot.reclaim().unwrap() {}
        let holding = |used: &&usize| **used > 0;
        assert_eq!(reboot.settings.used.iter().filter(holding).count(), 1);
        assert!(reboot.save(Setting::Name(Label::default())));
        assert_eq!(
            Store::open(reboot.flash).unwrap().settings(),
            Settings {
                brightness: 100,
                ..Settings::default()
            }
        );
    }

    #[test]
    fn torn_program_and_interrupted_collection_preserve_the_previous_save() {
        let mut store = Store::open(Flash::default()).unwrap();
        assert!(store.save(Setting::Brightness(20)));
        assert!(store.save(Setting::Brightness(30)));
        // A partial record counts as written only once its checksum is present. The rest of
        // the slot stays erased.
        let record = store.settings.encode(
            store.settings.sequence + 1,
            Settings {
                brightness: 40,
                ..store.settings()
            },
        );
        let content = record.iter().rposition(|&byte| byte != 0xff).unwrap() + 1;
        for bytes in 0..RECORD {
            let mut reboot = Store::open(store.flash.clone()).unwrap();
            reboot.flash.write_limit = bytes;
            assert_eq!(reboot.save(Setting::Brightness(40)), bytes >= content);
            let kept = if bytes >= content { 40 } else { 30 };
            let mut reboot = Store::open(reboot.flash).unwrap();
            assert_eq!(reboot.settings().brightness, kept);
            assert_eq!(reboot.reclaim(), Ok(bytes > 0));
            assert_eq!(
                Store::open(reboot.flash).unwrap().settings().brightness,
                kept
            );
        }
        assert!(store.save(Setting::Brightness(40)));
        let stale = store.settings.base as usize;
        for erased in 0..=SECTOR {
            let mut flash = store.flash.clone();
            flash.data[stale..stale + erased].fill(0xff);
            assert_eq!(Store::open(flash).unwrap().settings().brightness, 40);
        }
    }

    #[test]
    fn presets_persist_beside_settings_and_survive_a_torn_save() {
        use PresetChange::{Boot, Remove, Save};
        let mut policies = [PowerPolicy::Automatic; PORT_COUNT];
        policies[2] = PowerPolicy::Supply(Setpoint {
            millivolts: 12_000,
            milliamps: 2000,
        });
        let bench = iasis_protocol::Preset {
            name: Label::new("Bench").unwrap(),
            policies,
        };
        let mut store = Store::open(Flash::default()).unwrap();
        assert!(store.save(Setting::Brightness(20)));
        assert!(store.change_presets(Save(1, bench)));
        assert!(!store.change_presets(Save(0, bench)));
        assert!(!store.change_presets(Boot(Some(0))));
        let saved = store.presets();
        assert_eq!(saved.slots[1], Some(bench));

        let mut reboot = Store::open(store.flash).unwrap();
        assert_eq!(
            (reboot.presets(), reboot.settings().brightness),
            (saved, 20)
        );
        // The test sector holds 1 preset record.
        reboot.flash.write_limit = 8;
        assert!(!reboot.change_presets(Boot(Some(1))));
        reboot.flash.write_limit = SECTOR;
        let mut reboot = Store::open(reboot.flash).unwrap();
        assert_eq!(reboot.presets(), saved);
        reboot.reclaim().unwrap();
        assert!(reboot.change_presets(Boot(Some(1))));
        assert_eq!(reboot.presets().at_boot(), saved.slots[1]);
        reboot.reclaim().unwrap();
        assert!(reboot.change_presets(Remove(1)));
        let last = Store::open(reboot.flash).unwrap();
        assert_eq!(
            (last.presets(), last.settings().brightness),
            (Presets::default(), 20)
        );
    }

    #[test]
    fn settings_carry_over_from_the_layout_with_2_sectors_each() {
        let mut flash = Flash::default();
        let log = Store::open(flash.clone()).unwrap().settings;
        let settings = Settings {
            brightness: 70,
            ..Settings::default()
        };
        // Settings were in the last 2 sectors and presets in the 2 before them, where the
        // settings now extend.
        let end = flash.data.len();
        flash.data[end - SECTOR..][..RECORD].copy_from_slice(&log.encode(7, settings));
        flash.data[end - 4 * SECTOR..][..SECTOR].fill(0x5a);
        let mut store = Store::open(flash).unwrap();
        assert_eq!(
            (store.settings(), store.presets()),
            (settings, Presets::default())
        );
        assert_eq!([store.reclaim(), store.reclaim()], [Ok(true), Ok(false)]);
        assert!(store.save(Setting::Brightness(80)));
        assert_eq!(Store::open(store.flash).unwrap().settings().brightness, 80);
    }
}
