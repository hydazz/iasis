//! Internet sharing preferences and the live state published by the agent.

use std::{
    fs, io,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::watch::Watch;

#[cfg(unix)]
pub mod apple;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(unix)]
mod supervisor;

#[cfg(target_os = "macos")]
pub use crate::topology::ncm_interfaces as interfaces;

#[cfg(target_os = "linux")]
pub fn interfaces() -> io::Result<std::collections::BTreeMap<u64, String>> {
    crate::topology::linux::ncm_interfaces(apple::public_ncm_control)
}

const SUPPORTED: bool = cfg!(unix);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Settings {
    enabled: bool,
}

use iasis_api::Sharing as State;

/// The supervisor thread owns the gateways: starting one can wait on the sharing helper and
/// stopping one waits for its process. The lock guards only the published state.
pub(crate) struct Sharing {
    file: PathBuf,
    state: Mutex<State>,
    changes: Arc<Watch>,
}

impl Sharing {
    pub fn open(file: PathBuf, changes: Arc<Watch>) -> Self {
        let settings: Settings = match fs::File::open(&file) {
            Ok(reader) => serde_json::from_reader(reader).map_err(io::Error::other),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(e) => Err(e),
        }
        .unwrap_or_else(|error| {
            log::error!(
                "Sharing disabled: could not read {}: {error}",
                file.display()
            );
            Settings::default()
        });
        Self {
            file,
            changes,
            state: Mutex::new(State {
                enabled: settings.enabled && SUPPORTED,
                ..State::default()
            }),
        }
    }

    /// None where the host can't share.
    pub fn state(&self) -> Option<State> {
        SUPPORTED.then(|| self.state.lock().unwrap().clone())
    }

    pub fn configure(&self, enabled: bool) -> Result<()> {
        ensure!(
            !enabled || SUPPORTED,
            "This host can't share its internet connection over USB"
        );
        let mut state = self.state.lock().unwrap();
        if state.enabled == enabled {
            return Ok(());
        }
        let parent = self.file.parent().context("missing settings directory")?;
        fs::create_dir_all(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut tmp, &Settings { enabled })?;
        tmp.persist(&self.file)?;
        log::info!(
            "Internet sharing turned {}",
            if enabled { "on" } else { "off" }
        );
        state.enabled = enabled;
        state.ready = false;
        state.problem = None;
        state.ports.clear();
        drop(state);
        // The supervisor starts or stops gateways on its next pass.
        self.changes.changed();
        Ok(())
    }
}
