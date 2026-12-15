use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

use restorekit::device;
use serde::{Deserialize, Serialize};

use crate::{images::Store, topology::UsbDevice};

/// Identification evidence for one ECID.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DeviceModel {
    identifier: Option<String>,
    hardware: Option<(u16, u8)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    serial_chip: Option<u16>,
}

impl DeviceModel {
    pub(crate) fn read(device: &UsbDevice) -> Self {
        let Some(apple) = &device.apple else {
            return Self::default();
        };
        Self {
            identifier: apple.model.clone().filter(|name| !name.is_empty()),
            hardware: apple.hardware,
            serial_chip: apple.serial_chip,
        }
    }

    #[cfg(test)]
    pub(crate) fn of(identifier: Option<&str>, hardware: Option<(u16, u8)>) -> Self {
        Self {
            identifier: identifier.map(str::to_owned),
            hardware,
            serial_chip: None,
        }
    }

    pub(crate) fn identifier(&self) -> Option<&str> {
        self.identifier.as_deref()
    }

    pub(crate) fn hardware(&self) -> Option<(u32, u32)> {
        self.hardware
            .map(|(chip, board)| (chip.into(), board.into()))
    }

    pub(crate) fn name(&self, store: Option<&Store>) -> Option<String> {
        store
            .and_then(|store| store.device_name(self.identifier(), self.hardware()))
            .or_else(|| {
                let model = match self.hardware {
                    Some((chip, board)) => device::lookup(chip, board),
                    None => device::lookup_identifier(self.identifier()?),
                }?;
                Some(model.name.to_owned())
            })
            .or_else(|| self.identifier.clone())
    }

    pub(crate) fn chip(&self) -> Option<u16> {
        self.hardware.map(|(chip, _)| chip).or(self.serial_chip)
    }

    fn resolve(&mut self) {
        if let Some((chip, board)) = self.hardware {
            self.serial_chip = None;
            if let Some(model) = device::lookup(chip, board) {
                self.identifier = Some(model.identifier.to_owned());
            }
        } else if self.serial_chip.is_some() {
            // A chip can rule out a cached USB name but can't confirm it.
            self.identifier = None;
        }
    }
}

impl std::fmt::Display for DeviceModel {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (&self.identifier, self.hardware) {
            (Some(identifier), _) => formatter.write_str(identifier),
            (None, Some((chip, board))) => write!(formatter, "CPID:{chip:04X} BDID:{board:02X}"),
            (None, None) => formatter.write_str("an unidentified model"),
        }
    }
}

#[derive(Default)]
pub(crate) struct Models {
    file: Option<PathBuf>,
    /// Hardware serials observed during this agent session.
    serials: Mutex<BTreeMap<u64, String>>,
    entries: Mutex<BTreeMap<String, DeviceModel>>,
}

impl Models {
    pub(crate) fn open(path: PathBuf) -> Self {
        let entries = fs::read(&path)
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        Self {
            file: Some(path),
            serials: Mutex::default(),
            entries: Mutex::new(entries),
        }
    }

    pub(crate) fn model(&self, ecid: u64) -> Option<DeviceModel> {
        let mut model = self
            .entries
            .lock()
            .unwrap()
            .get(&format!("{ecid:016x}"))
            .cloned()?;
        model.resolve();
        Some(model)
    }

    pub(crate) fn restore_issue(&self, ecid: u64) -> Option<&'static str> {
        crate::restore::restore_issue(self.model(ecid)?.chip()?.into())
    }

    pub(crate) fn supports_setup(&self, ecid: Option<u64>, device: Option<&UsbDevice>) -> bool {
        // Setup only needs the family, including when the USB model was rejected.
        let live = device.and_then(|d| {
            let apple = d.apple.as_ref()?;
            apple.model.as_deref().or_else(|| d.product_name())
        });
        if let Some(kind) = live.filter(|kind| !kind.is_empty()) {
            return crate::post_restore::supports(kind);
        }
        ecid.and_then(|id| self.model(id))
            .as_ref()
            .and_then(DeviceModel::identifier)
            .is_some_and(crate::post_restore::supports)
    }

    pub(crate) fn name(&self, ecid: u64, store: Option<&Store>) -> Option<String> {
        self.model(ecid)?.name(store)
    }

    pub(crate) fn serial(&self, ecid: u64) -> Option<String> {
        self.serials.lock().unwrap().get(&ecid).cloned()
    }

    pub(crate) fn remember_serial(&self, ecid: u64, serial: &str) {
        self.serials
            .lock()
            .unwrap()
            .entry(ecid)
            .or_insert_with(|| serial.to_owned());
    }

    pub(crate) fn remember(&self, ecid: u64, device: &UsbDevice) {
        if ecid == 0 {
            return;
        }
        let Some(apple) = &device.apple else {
            return;
        };
        if let Some(serial) = apple.serial.as_deref() {
            self.remember_serial(ecid, serial);
        }
        self.record(ecid, DeviceModel::read(device));
    }

    pub(crate) fn remember_board(&self, device: &UsbDevice, chip: u16, board: u8) {
        let Some(apple) = &device.apple else {
            return;
        };
        let Some(ecid) = apple.target_ecid() else {
            return;
        };
        if apple.serial_chip.is_some_and(|id| id != chip) {
            return;
        }
        let model = DeviceModel {
            hardware: Some((chip, board)),
            ..DeviceModel::default()
        };
        self.record(ecid, model);
    }

    fn record(&self, ecid: u64, mut model: DeviceModel) {
        let key = format!("{ecid:016x}");
        let mut entries = self.entries.lock().unwrap();
        let known = entries.get(&key);
        if let Some(known) = known
            && model.hardware.is_none()
            && model
                .chip()
                .zip(known.chip())
                .is_none_or(|(live, saved)| live == saved)
        {
            model.hardware = known.hardware;
            model.serial_chip = model.serial_chip.or(known.serial_chip);
            model.identifier = model.identifier.or_else(|| known.identifier.clone());
        }
        model.resolve();
        if Some(&model) == known {
            return;
        }
        if model == DeviceModel::default() {
            return;
        }
        entries.insert(key, model);
        if let Some(path) = &self.file
            && let Err(error) = save(path, &entries)
        {
            log::error!(
                "Could not save device models at {}: {error}",
                path.display()
            );
        }
    }
}

fn save(path: &Path, entries: &BTreeMap<String, DeviceModel>) -> anyhow::Result<()> {
    let dir = path.parent().expect("model cache has a directory");
    fs::create_dir_all(dir)?;
    let mut temporary = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(temporary.as_file_mut(), entries)?;
    temporary.persist(path)?;
    Ok(())
}
