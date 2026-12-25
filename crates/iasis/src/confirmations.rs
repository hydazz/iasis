//! The hazards the CLI and apps no longer ask about. One answer serves them all.

use std::{collections::BTreeSet, fs, io, path::PathBuf, sync::Mutex};

use anyhow::{Context, Result};
use iasis_api::{Confirmations, Hazard};

pub(crate) struct Store {
    file: PathBuf,
    skipped: Mutex<BTreeSet<Hazard>>,
}

impl Store {
    pub fn open(file: PathBuf) -> Self {
        let read = match fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeSet::new()),
            Err(error) => Err(error),
        };
        let skipped = read.unwrap_or_else(|error| {
            log::error!(
                "Asking before every hazard: could not read {}: {error}",
                file.display()
            );
            BTreeSet::new()
        });
        Self {
            file,
            skipped: Mutex::new(skipped),
        }
    }

    pub fn get(&self) -> Confirmations {
        let skipped = self.skipped.lock().unwrap();
        Confirmations::new(|hazard| !skipped.contains(&hazard))
    }

    pub fn set(&self, hazard: Hazard, ask: bool) -> Result<()> {
        let mut skipped = self.skipped.lock().unwrap();
        let mut changed = skipped.clone();
        if ask {
            changed.remove(&hazard);
        } else {
            changed.insert(hazard);
        }
        if changed == *skipped {
            return Ok(());
        }
        let parent = self.file.parent().context("missing settings directory")?;
        fs::create_dir_all(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut tmp, &changed)?;
        tmp.persist(&self.file)?;
        *skipped = changed;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_outlives_the_agent_and_an_unreadable_file_asks_again() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("confirmations.json");
        let store = Store::open(file.clone());
        assert!(store.get().power_supply.ask && store.get().boot_preset.ask);
        store.set(Hazard::PowerSupply, false).unwrap();
        let reopened = Store::open(file.clone());
        assert!(!reopened.get().power_supply.ask && reopened.get().boot_preset.ask);
        reopened.set(Hazard::PowerSupply, true).unwrap();
        assert!(Store::open(file.clone()).get().power_supply.ask);
        fs::write(&file, "{").unwrap();
        assert!(Store::open(file).get().power_supply.ask);
    }
}
