//! Internet sharing preferences and the live state published by the agent.

use std::{
    fs, io,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[cfg(unix)]
use crate::history::{Explained, Reason, reason};
use crate::{history::history, watch::Watch};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(unix)]
mod supervisor;

const SUPPORTED: bool = cfg!(unix);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Settings {
    enabled: bool,
}

use iasis_api::Sharing as State;

/// What the history calls the gateway process's messages, which can hold addresses and
/// interface names.
#[cfg(unix)]
const PROBLEMS: &[(&str, &str)] = &[
    (
        "couldn't open this USB attachment",
        "the sharing helper couldn't open the attachment",
    ),
    (
        "interface disappeared",
        "the USB Ethernet interface disappeared",
    ),
    ("attachment disappeared", "the USB attachment disappeared"),
    ("attachment changed", "the USB attachment changed"),
    ("packet capture", "no permission to capture packets"),
    ("read USB Ethernet", "USB Ethernet read failed"),
];

/// Name a message from the gateway process, with the operating system's text for its code.
#[cfg(unix)]
fn problem(text: &str) -> Explained {
    let name = PROBLEMS.iter().find(|(part, _)| text.contains(part));
    let code = text.split_once("(os error ");
    let code = code.and_then(|(_, rest)| rest.split_once(')')?.0.parse().ok());
    let cause = code.map(|code| Reason::of(&io::Error::from_raw_os_error(code)));
    let reason = match (name, cause) {
        (Some((_, name)), Some(cause)) => reason!("{}: {}", *name, cause),
        (Some((_, name)), None) => (*name).into(),
        (None, Some(cause)) => cause,
        (None, None) => {
            log::warn!("Internet sharing: {text}");
            Reason::default()
        }
    };
    Explained::new(reason, text.to_owned())
}

pub(crate) struct Sharing {
    file: PathBuf,
    inner: Mutex<Runtime>,
    changes: Arc<Watch>,
}

struct Runtime {
    state: State,
    #[cfg(unix)]
    gateways: supervisor::Gateways,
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
            inner: Mutex::new(Runtime {
                state: State {
                    enabled: settings.enabled && SUPPORTED,
                    problem: (!SUPPORTED)
                        .then(|| "USB Internet Sharing requires a macOS or Linux host".into()),
                    ..State::default()
                },
                #[cfg(unix)]
                gateways: Default::default(),
            }),
        }
    }

    pub fn state(&self) -> State {
        self.inner.lock().unwrap().state.clone()
    }

    pub fn configure(&self, enabled: bool) -> Result<()> {
        ensure!(
            !enabled || SUPPORTED,
            "USB Internet Sharing requires a macOS or Linux host"
        );
        let mut runtime = self.inner.lock().unwrap();
        let state = &mut runtime.state;
        if state.enabled == enabled {
            return Ok(());
        }
        let parent = self.file.parent().context("missing settings directory")?;
        fs::create_dir_all(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut tmp, &Settings { enabled })?;
        tmp.persist(&self.file)?;
        history!(
            Info,
            "internet sharing turned {}",
            if enabled { "on" } else { "off" }
        );
        state.enabled = enabled;
        state.problem = None;
        state.ports.clear();
        #[cfg(unix)]
        runtime.gateways.clear();
        drop(runtime);
        self.changes.changed();
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::history::tests::PRIVATE;

    #[test]
    fn a_gateway_message_keeps_its_name_and_code_but_nothing_else() {
        let reason = |text: &str| problem(text).reason().to_string();
        for private in PRIVATE {
            let text = format!("{private}: USB Ethernet interface disappeared on {private}");
            assert_eq!(problem(&text).to_string(), text);
            assert_eq!(reason(&text), "the USB Ethernet interface disappeared");
            assert_eq!(reason(private), Reason::default().to_string());
        }
        let refused = io::Error::from_raw_os_error(1);
        assert_eq!(
            reason(&format!("open en5: packet capture: {refused}")),
            format!("no permission to capture packets: {refused}")
        );
        assert_eq!(reason(&format!("en5: {refused}")), refused.to_string());
    }
}
