use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};

use crate::{images::Store, topology::UsbDevice};

/// The model an ECID belongs to. The agent saves nothing else about a device.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DeviceModel {
    identifier: Option<String>,
    hardware: Option<(u32, u32)>,
}

impl DeviceModel {
    pub(crate) fn read(device: &UsbDevice) -> Self {
        let Some(apple) = &device.apple else {
            return Self::default();
        };
        Self {
            identifier: apple.model.clone().filter(|name| !name.is_empty()),
            hardware: apple
                .hardware
                .map(|(chip, board)| (u32::from(chip), u32::from(board))),
        }
    }

    #[cfg(test)]
    pub(crate) fn of(identifier: Option<&str>, hardware: Option<(u32, u32)>) -> Self {
        Self {
            identifier: identifier.map(str::to_owned),
            hardware,
        }
    }

    pub(crate) fn identifier(&self) -> Option<&str> {
        self.identifier.as_deref()
    }

    pub(crate) fn hardware(&self) -> Option<(u32, u32)> {
        self.hardware
    }

    pub(crate) fn name(&self, store: Option<&Store>) -> Option<String> {
        store
            .and_then(|store| store.device_name(self.identifier(), self.hardware))
            .or_else(|| {
                let model = match self.hardware {
                    Some((chip, board)) => {
                        restorekit::device::lookup(chip.try_into().ok()?, board.try_into().ok()?)
                    }
                    None => restorekit::device::lookup_identifier(self.identifier()?),
                }?;
                Some(model.name.to_owned())
            })
            .or_else(|| self.identifier.clone())
    }

    fn with_known(mut self, known: &Self) -> Self {
        let conflict = self
            .identifier
            .as_ref()
            .zip(known.identifier.as_ref())
            .is_some_and(|(a, b)| a != b)
            || self
                .hardware
                .zip(known.hardware)
                .is_some_and(|(a, b)| a != b);
        if !conflict {
            self.identifier = self.identifier.or_else(|| known.identifier.clone());
            self.hardware = self.hardware.or(known.hardware);
        }
        self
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
        let entries = self.entries.lock().unwrap();
        entries.get(&format!("{ecid:016x}")).cloned()
    }

    pub(crate) fn supports_setup(&self, ecid: Option<u64>, device: Option<&UsbDevice>) -> bool {
        if let Some(kind) = device.and_then(|d| d.apple.as_ref()?.model.as_deref())
            && !kind.is_empty()
        {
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
        if let Some(serial) = device
            .apple
            .as_ref()
            .and_then(|apple| apple.serial.as_deref())
        {
            self.remember_serial(ecid, serial);
        }
        let mut model = DeviceModel::read(device);
        if model == DeviceModel::default() {
            return;
        }
        let key = format!("{ecid:016x}");
        let mut entries = self.entries.lock().unwrap();
        if let Some(known) = entries.get(&key) {
            model = model.with_known(known);
            if &model == known {
                return;
            }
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
