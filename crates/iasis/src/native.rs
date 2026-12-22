//! Restore workers, device identification and USB multiplexing for the host.

use std::{
    io,
    path::{Path, PathBuf},
    process::Command,
};

use iasis_api::EraseVerdict;
use serde::{Deserialize, Serialize};

use restorekit::PostRestoreAction;

use crate::{
    identity::{AppleDevice, AppleMode, Identity, IdentitySource},
    restore::Operation,
    topology::Snapshot,
};

#[cfg(windows)]
mod driver;
pub mod mux;

const WORKER: &str = "worker";

/// Newline-delimited worker records on stdout. Exit without a terminal record means the
/// worker was interrupted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "record", rename_all = "snake_case")]
pub(crate) enum Record {
    Step {
        step: u32,
        name: String,
        progress: f32,
    },
    DeviceOperation {
        code: u32,
        name: String,
    },
    /// Erase verification reported by the device.
    Obliteration(EraseVerdict),
    Finished,
    Failed {
        summary: String,
        tail: String,
        retryable: bool,
    },
}

/// Dispatch private worker modes before parsing the host CLI.
pub fn run_if_worker() {
    let mut arguments = std::env::args_os().skip(1);
    if arguments.next().is_some_and(|argument| argument == WORKER) {
        crate::logging::terminal();
        let arguments: Vec<_> = arguments.collect();
        std::process::exit(match worker::run(&arguments) {
            Ok(()) => 0,
            Err(error) => {
                log::error!("{error}");
                1
            }
        });
    }
}

pub(crate) fn program() -> io::Result<PathBuf> {
    std::env::current_exe()
}

/// Run one restore per process. Native restore state is process-wide.
pub(crate) fn worker_command(
    program: &Path,
    operation: Operation,
    after: PostRestoreAction,
    ecid: u64,
    ipsw: &Path,
) -> Command {
    let verb = match operation {
        Operation::Restore => "erase",
        Operation::Revive => "revive",
    };
    let ending = match after {
        PostRestoreAction::Reboot => "reboot",
        PostRestoreAction::Shutdown => "shutdown",
    };
    let mut command = Command::new(program);
    command
        .args([WORKER, verb, &format!("{ecid:016x}")])
        .arg(ipsw)
        .arg(ending);
    command
}

/// Read missing identity from KIS, BOS or macOS RemoteXPC. A running Neo stalls the BOS
/// request. Linux reserves the KIS device for its tunnel outside active jobs.
pub(crate) fn identify(snapshot: &mut Snapshot, mask: u8) {
    use restorekit::device;

    #[cfg(target_os = "macos")]
    let remote = std::cell::LazyCell::new(device::remote_ecids);
    for slot in &mut snapshot.ports {
        if mask & (1 << slot.port.index()) == 0 {
            continue;
        }
        let Some(target) = slot.target_mut() else {
            continue;
        };
        let kis = target.product_id == device::KIS_PID;
        if kis {
            if let Some(apple) = &mut target.apple
                && matches!(
                    apple.identity,
                    Identity::Known {
                        source: IdentitySource::Kis,
                        ..
                    }
                )
            {
                apple.mode = AppleMode::Kis;
                apple.identity = Identity::Missing;
                apple.model = None;
                apple.hardware = None;
                apple.serial = None;
            }
        } else if !target
            .apple
            .as_ref()
            .is_some_and(|apple| apple.ecid().is_none() && apple.mode == AppleMode::Booted)
        {
            continue;
        }
        let Some(info) = target.info.clone() else {
            continue;
        };
        let Some(apple) = &mut target.apple else {
            continue;
        };
        if !kis {
            let read = device::read_ecid(&info)
                .filter(|&ecid| ecid != 0)
                .map(|ecid| (ecid, IdentitySource::Bos));
            #[cfg(target_os = "macos")]
            let read = read.or_else(|| {
                let ecid = remote.get(info.serial_number()?)?;
                Some((*ecid, IdentitySource::ServiceDiscovery))
            });
            if let Some((ecid, source)) = read {
                apple.identity = Identity::Known { ecid, source };
            }
            continue;
        }
        // A Linux job can reach the device before its new tunnel has identified it.
        let read = if cfg!(target_os = "linux") {
            device::from_usb_uncached(&info)
        } else {
            device::from_usb(&info)
        };
        if let Some(identified) = AppleDevice::from_kis(read) {
            *apple = identified;
        }
    }
}

mod worker {
    use std::{
        error::Error,
        ffi::{OsStr, OsString},
        fs::{self, File},
        io::{self, Write},
        path::Path,
        sync::Mutex,
        thread,
    };

    use iasis_api::EraseVerdict;
    use restorekit::{Event, Mode, PostRestoreAction, restore::restore_attempt};

    use super::Record;

    type Result<T> = std::result::Result<T, Box<dyn Error>>;

    pub(super) fn run(arguments: &[OsString]) -> Result<()> {
        match arguments {
            [command, ecid, ipsw, ending] if command == "erase" || command == "revive" => {
                let mode = if command == "erase" {
                    Mode::Erase
                } else {
                    Mode::Revive
                };
                let after = match ending.to_str() {
                    Some("reboot") => PostRestoreAction::Reboot,
                    Some("shutdown") => PostRestoreAction::Shutdown,
                    _ => return Err("invalid post-restore action".into()),
                };
                attempt(ecid, Path::new(ipsw), mode, after)
            }
            #[cfg(windows)]
            [command] if command == "winusb" => super::driver::serve(),
            _ => Err("invalid worker arguments".into()),
        }
    }

    fn attempt(ecid: &OsStr, ipsw: &Path, mode: Mode, after: PostRestoreAction) -> Result<()> {
        let ecid = ecid
            .to_str()
            .and_then(|id| u64::from_str_radix(id, 16).ok())
            .filter(|&ecid| ecid != 0)
            .ok_or("invalid ECID")?;
        let cache = std::env::current_dir()?.join("cache");
        fs::create_dir_all(&cache)?;
        let records = Mutex::new(records()?);
        let send = |record: &Record| {
            let mut records = records.lock().unwrap();
            let _ = serde_json::to_writer(&mut *records, record)
                .map_err(io::Error::from)
                .and_then(|()| records.write_all(b"\n"));
        };
        // The agent holds stdin open for the worker's lifetime. EOF ends an orphaned restore.
        thread::spawn(|| {
            let _ = io::copy(&mut io::stdin(), &mut io::sink());
            std::process::exit(2);
        });
        let mut signing = Signing::default();
        let mut report = |event: Event| match event {
            Event::RestoreStep {
                step,
                name,
                progress,
            } => {
                send(&Record::Step {
                    step,
                    name,
                    progress,
                });
            }
            Event::DeviceOperation { code, name } => {
                send(&Record::DeviceOperation { code, name });
            }
            Event::Obliteration { status, detail } => {
                // RestoreKit sends the device's verdict even when the installation fails.
                let erase = match status.as_str() {
                    "confirmed" => EraseVerdict::Confirmed { evidence: detail },
                    "failed" => EraseVerdict::Failed { evidence: detail },
                    "unconfirmed" => EraseVerdict::Unconfirmed,
                    _ => {
                        log::warn!("Unknown erase verdict {status}: {detail}");
                        return;
                    }
                };
                send(&Record::Obliteration(erase));
            }
            Event::LogLine { level, line } => {
                signing.observe(&line);
                log::log!(relayed(level, &line), "{line}");
            }
            _ => {}
        };
        let result = restore_attempt(ipsw, ecid, Some(&cache), mode, after, false, &mut report);
        let record = match result {
            Ok(_) => Record::Finished,
            Err(error) => failed(error, signing),
        };
        send(&record);
        match record {
            Record::Finished => Ok(()),
            _ => Err("the restore did not finish".into()),
        }
    }

    /// idevicerestore logs the device's checkpoints at verbose, but they show where a restore
    /// failed. Keep each one's start and end, and warn of those that fail or carry a note.
    pub(super) fn relayed(level: i32, line: &str) -> log::Level {
        use log::Level;
        use restorekit_sys::{LL_ERROR, LL_INFO, LL_NOTICE, LL_VERBOSE, LL_WARNING};

        if let Some((_, checkpoint)) = line.split_once("CHECKPOINT_JSON ")
            && let Ok(checkpoint) = serde_json::from_str::<serde_json::Value>(checkpoint)
        {
            let failed = checkpoint["CHECKPOINT_RESULT"].as_i64().unwrap_or(0) != 0;
            let noted = |key| checkpoint.get(key).is_some();
            if failed || noted("CHECKPOINT_ERROR") || noted("CHECKPOINT_WARNING") {
                return Level::Warn;
            }
        }
        if line.starts_with("Checkpoint started") || line.starts_with("Checkpoint completed") {
            return Level::Info;
        }
        match level {
            LL_ERROR => Level::Error,
            LL_WARNING => Level::Warn,
            LL_NOTICE | LL_INFO => Level::Info,
            LL_VERBOSE => Level::Debug,
            _ => Level::Trace,
        }
    }

    /// Ignore generic failure trailers so the device's specific error survives.
    const RESTATED: [&str; 2] = [
        "Unable to successfully restore device",
        "Unable to restore device",
    ];

    // The lines distinguishing a failed nonce read from a failed request are below
    // warning level, so they don't reach RestoreKit's error tail.
    #[derive(Default)]
    pub(super) enum Signing {
        #[default]
        Unknown,
        MissingNonce,
        RequestFailed,
    }

    impl Signing {
        pub(super) fn observe(&mut self, line: &str) {
            match line {
                "Unable to get nonce from device" => *self = Self::MissingNonce,
                "ERROR: Unable to send TSS request" => *self = Self::RequestFailed,
                "Received SHSH blobs" => *self = Self::Unknown,
                _ => {}
            }
        }

        fn advice(&self, tail: &str) -> Option<&'static str> {
            let preceding = tail.strip_suffix("Unable to get SHSH blobs for this device")?;
            match self {
                // A first nonce read can fail harmlessly on older firmware.
                Self::MissingNonce
                    if preceding.ends_with("Unable to add img4 tags to TSS request\n") =>
                {
                    Some(
                        "Couldn't read the device over USB before signing. Wait for the same device to return in DFU or recovery, then try again.",
                    )
                }
                // A refusal and a network failure look identical without libtatsu debug output.
                Self::RequestFailed => Some(
                    "Couldn't get a signature from Apple. Check the internet connection and use a signed image for this device.",
                ),
                _ => None,
            }
        }
    }

    /// Name a failure the device reported, else the error's last useful line.
    pub(super) fn failed(error: restorekit::Error, signing: Signing) -> Record {
        let tail = error.to_string();
        let summary = match &error {
            restorekit::Error::DeviceReportedFailure { status, .. } => {
                format!("The device reported {status}")
            }
            restorekit::Error::RestoreFailed { log_tail, .. }
                if let Some(advice) = signing.advice(log_tail) =>
            {
                return Record::Failed {
                    summary: advice.into(),
                    tail,
                    retryable: false,
                };
            }
            // Keep the last useful device or library error with the failed result.
            _ => tail
                .lines()
                .rev()
                .map(str::trim)
                .find(|line| !line.is_empty() && !RESTATED.contains(line))
                .unwrap_or("The restore failed")
                .to_owned(),
        };
        Record::Failed {
            summary,
            tail,
            // A Mac retry starts from DFU, which is what an interrupted firmware command needs.
            retryable: error.is_transient_restore_failure() || error.needs_fresh_dfu(),
        }
    }

    /// Reserve stdout for worker records and redirect native library output to stderr.
    #[cfg(unix)]
    fn records() -> io::Result<File> {
        use std::os::fd::AsFd;

        let records = File::from(io::stdout().as_fd().try_clone_to_owned()?);
        nix::unistd::dup2_stdout(io::stderr())?;
        Ok(records)
    }

    /// Redirect the C runtime descriptors too. Native libraries write to them directly.
    #[cfg(windows)]
    fn records() -> io::Result<File> {
        use std::os::windows::io::AsHandle;

        unsafe extern "C" {
            fn _dup2(from: i32, to: i32) -> i32;
        }
        let records = File::from(io::stdout().as_handle().try_clone_to_owned()?);
        // SAFETY: descriptors 1 and 2 are the C runtime's standard streams.
        if unsafe { _dup2(2, 1) } != 0 {
            return Err(io::Error::other("cannot send stdout to stderr"));
        }
        Ok(records)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_restore_names_what_the_device_reported() {
        use restorekit::{DeviceStatus, Error};
        let failed = |error| worker::failed(error, worker::Signing::default());
        let Record::Failed {
            summary,
            tail,
            retryable: false,
        } = failed(Error::DeviceReportedFailure {
            status: DeviceStatus(6),
            log_tail: "Could not read data (-256). Aborting.".into(),
        })
        else {
            panic!("finished on a failure the device reported");
        };
        assert!(summary.contains("Disk Failure"), "{summary}");
        assert!(tail.ends_with("Aborting."));
        let Record::Failed { summary, .. } = failed(Error::RestoreFailed {
            status: -1,
            log_tail: "Unable to send iBEC\nUnable to place device into recovery mode".into(),
        }) else {
            panic!("finished on a failed restore");
        };
        assert_eq!(summary, "Unable to place device into recovery mode");
        let Record::Failed {
            summary,
            tail,
            retryable: true,
        } = failed(Error::RestoreFailed {
            status: -11,
            log_tail: "Could not read data (-256). Aborting.\nUnable to restore device".into(),
        })
        else {
            panic!("finished on a failed restore");
        };
        assert_eq!(summary, "Could not read data (-256). Aborting.");
        assert!(tail.ends_with("Unable to restore device"));
        assert!(matches!(
            failed(Error::FirmwareInterrupted {
                log_tail: "Unable to execute Ap,RestoreDCP2".into(),
            }),
            Record::Failed {
                retryable: true,
                ..
            }
        ));
    }

    #[test]
    fn a_lost_device_before_signing_and_a_failed_request_need_different_recovery() {
        const NONCE: &str = "Unable to get nonce from device";
        const REQUEST: &str = "ERROR: Unable to send TSS request";
        const SHSH: &str = "Unable to get SHSH blobs for this device";
        let lost = format!(
            "Device is in an invalid state\nDevice is in an invalid state\n\
             Unable to add img4 tags to TSS request\n{SHSH}"
        );
        let replay = |lines: &[&str], log_tail: &str| {
            let mut signing = worker::Signing::default();
            for line in lines {
                signing.observe(line);
            }
            let error = restorekit::Error::RestoreFailed {
                status: -1,
                log_tail: log_tail.into(),
            };
            let Record::Failed {
                summary,
                tail,
                retryable: false,
            } = worker::failed(error, signing)
            else {
                panic!("signing failure must stop the job");
            };
            assert!(tail.ends_with(log_tail));
            summary
        };
        let usb = replay(
            &["Getting ApNonce failed", NONCE, "Getting SepNonce failed"],
            &lost,
        );
        assert!(usb.contains("USB") && usb.contains("same device"), "{usb}");
        let request = replay(&[REQUEST], SHSH);
        assert!(
            request.contains("signed image") && request.contains("internet"),
            "{request}"
        );
        assert_eq!(replay(&[NONCE, REQUEST], SHSH), request);
        assert_eq!(replay(&[NONCE, "Received SHSH blobs"], &lost), SHSH);
        assert_eq!(replay(&[NONCE], SHSH), SHSH);
        assert_eq!(replay(&[], &lost), SHSH);
    }

    #[test]
    fn the_agent_hears_idevicerestore_at_its_levels_and_each_checkpoint() {
        use log::Level;
        use restorekit_sys::{LL_DEBUG, LL_ERROR, LL_INFO, LL_VERBOSE};

        let relayed = worker::relayed;
        assert_eq!(
            relayed(LL_ERROR, "Could not read data (-256). Aborting."),
            Level::Error
        );
        assert_eq!(relayed(LL_INFO, "Status: Restore Finished"), Level::Info);
        assert_eq!(
            relayed(LL_DEBUG, "Unknown message type received"),
            Level::Trace
        );
        let raw = "CHECKPOINT_RAW <?xml version=\"1.0\"?>\n<plist version=\"1.0\">\n<dict>";
        assert_eq!(relayed(LL_VERBOSE, raw), Level::Debug);
        let passed = r#"CHECKPOINT_JSON {"MsgType":"CheckpointMsg","CHECKPOINT_ID":1567,"CHECKPOINT_NAME":"format_effaceable_storage","CHECKPOINT_RESULT":0,"CHECKPOINT_COMPLETE":true}"#;
        assert_eq!(relayed(LL_VERBOSE, passed), Level::Debug);
        let failed = r#"CHECKPOINT_JSON {"MsgType":"CheckpointMsg","CHECKPOINT_ID":4914,"CHECKPOINT_RESULT":-1,"CHECKPOINT_COMPLETE":true,"CHECKPOINT_ERROR":"failed to copy response for AppleTCON"}"#;
        assert_eq!(relayed(LL_VERBOSE, failed), Level::Warn);
        let warned = r#"CHECKPOINT_JSON {"CHECKPOINT_ID":1,"CHECKPOINT_RESULT":0,"CHECKPOINT_WARNING":"slow"}"#;
        assert_eq!(relayed(LL_VERBOSE, warned), Level::Warn);
        for line in [
            "Checkpoint started   id: 0x61F (format_effaceable_storage)",
            "Checkpoint completed id: 0x61F (format_effaceable_storage) result=0",
        ] {
            assert_eq!(relayed(LL_VERBOSE, line), Level::Info);
        }
    }
}
