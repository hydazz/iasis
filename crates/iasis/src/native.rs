//! Restore workers, device identification and USB multiplexing for the host.

use std::{
    io,
    path::{Path, PathBuf},
    process::Command,
};

use iasis_protocol::LogLevel;
use serde::{Deserialize, Serialize};

use restorekit::PostRestoreAction;

use crate::{
    identity::{AppleMode, Identity, IdentitySource},
    restore::{Operation, message::Message},
    topology::Snapshot,
};

#[cfg(windows)]
mod driver;
pub(crate) mod mux;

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
    },
    /// A check the device makes. It has a result once it's complete.
    Checkpoint {
        id: u32,
        name: String,
        result: Option<i32>,
        noted: bool,
    },
    /// One of idevicerestore's log messages.
    Message {
        level: LogLevel,
        message: Message,
    },
    /// Erase verification reported by the device.
    Obliteration {
        status: String,
        detail: String,
    },
    Finished,
    Failed {
        summary: String,
        tail: String,
        retryable: bool,
        cause: Cause,
    },
}

/// Why a restore failed, without the text in [`Record::Failed`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Cause {
    /// The status the device reported.
    Device(u64),
    /// idevicerestore's return code, or RestoreKit's -1 for its own failures.
    Restore(i32),
    NoFinalStatus,
    Other,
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
    use restorekit::{UsbMode, device};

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
                device::remote_ecid(&info).map(|ecid| (ecid, IdentitySource::ServiceDiscovery))
            });
            if let Some((ecid, source)) = read {
                apple.identity = Identity::Known { ecid, source };
            }
            continue;
        }
        let read = device::from_usb(&info);
        let Some(ecid) = read.ecid.filter(|&ecid| ecid != 0) else {
            continue;
        };
        if read.mode == UsbMode::Kis
            && let Some(identity) = &read.identity
        {
            apple.identity = Identity::Known {
                ecid,
                source: IdentitySource::Kis,
            };
            apple.hardware = Some((identity.cpid, identity.bdid));
            apple.model = read.identifier().map(str::to_owned);
            apple.mode = AppleMode::KisDfu;
        }
    }
}

mod worker {
    use std::{
        collections::HashSet,
        error::Error,
        ffi::{OsStr, OsString},
        fs::{self, File},
        io::{self, Write},
        path::Path,
        sync::Mutex,
        thread,
    };

    use iasis_protocol::LogLevel;
    use log::Level;
    use restorekit::{Completion, Event, Mode, PostRestoreAction, Restore};

    use super::{Cause, Record};
    use crate::restore::message::{self, Message};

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
        let restore = Restore {
            cache_dir: Some(&cache),
            after,
            ..Restore::new(ipsw, ecid, mode)
        };
        let manifest = message::manifest(ipsw).unwrap_or_else(|error| {
            log::warn!("Couldn't read the IPSW's manifest for the log: {error:#}");
            HashSet::new()
        });
        let result = restore.attempt(&mut |event| match event {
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
            Event::DeviceOperation { code, .. } => send(&Record::DeviceOperation { code }),
            Event::Obliteration { status, detail } => {
                send(&Record::Obliteration { status, detail });
            }
            Event::LogLine {
                level,
                format,
                line,
            } => {
                let checkpoint = checkpoint(&line);
                let level = relayed(level, checkpoint.as_ref());
                log::log!(level, "{line}");
                match (checkpoint, level) {
                    (Some(checkpoint), _) => send(&checkpoint),
                    (None, Level::Error | Level::Warn | Level::Info) => {
                        if let Some(message) = Message::new(&format, &line, &manifest) {
                            // A restore can continue after an error, and its outcome is
                            // recorded separately.
                            let level = if level == Level::Info {
                                LogLevel::Info
                            } else {
                                LogLevel::Warning
                            };
                            send(&Record::Message { level, message });
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        });
        let record = ending(result);
        send(&record);
        match record {
            Record::Finished => Ok(()),
            _ => Err("the restore did not finish".into()),
        }
    }

    /// Read a checkpoint message without its notes, which are free text from the device.
    pub(super) fn checkpoint(line: &str) -> Option<Record> {
        let (_, message) = line.split_once("CHECKPOINT_JSON ")?;
        let message: serde_json::Value = serde_json::from_str(message).ok()?;
        // The device also sends a result of 0 when it starts a checkpoint.
        let complete = message["CHECKPOINT_COMPLETE"] == true;
        let noted = |key| message.get(key).is_some();
        Some(Record::Checkpoint {
            id: message["CHECKPOINT_ID"].as_u64()?.try_into().ok()?,
            name: message["CHECKPOINT_NAME"].as_str().unwrap_or("").into(),
            result: message["CHECKPOINT_RESULT"]
                .as_i64()
                .filter(|_| complete)
                .map(|result| result.try_into().unwrap_or(i32::MIN)),
            noted: noted("CHECKPOINT_ERROR") || noted("CHECKPOINT_WARNING"),
        })
    }

    /// Promote failed or warning checkpoints from the device to the agent's warning log.
    pub(super) fn relayed(level: i32, checkpoint: Option<&Record>) -> log::Level {
        use restorekit_sys::{LL_ERROR, LL_INFO, LL_NOTICE, LL_VERBOSE, LL_WARNING};

        if let Some(Record::Checkpoint { result, noted, .. }) = checkpoint
            && (result.unwrap_or(0) != 0 || *noted)
        {
            return Level::Warn;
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

    /// Require a final status from the restore OS before reporting success.
    pub(super) fn ending(result: restorekit::Result<Completion>) -> Record {
        let error = match result {
            Ok(_) => return Record::Finished,
            Err(error) => error,
        };
        let tail = error.to_string();
        let summary = match &error {
            restorekit::Error::DeviceReportedFailure { status, .. } => {
                format!("The device reported {status}")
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
            retryable: error.is_transient_restore_failure(),
            cause: match &error {
                restorekit::Error::DeviceReportedFailure { status, .. } => Cause::Device(status.0),
                restorekit::Error::RestoreFailed { status, .. } => Cause::Restore(*status),
                restorekit::Error::NoFinalStatus => Cause::NoFinalStatus,
                _ => Cause::Other,
            },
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
    fn only_the_device_finishing_its_restore_is_finished() {
        use restorekit::{Completion, DeviceStatus, Error, Obliteration};

        assert_eq!(
            worker::ending(Ok(Completion::Finished(Obliteration::Unconfirmed))),
            Record::Finished
        );
        let Record::Failed { summary, .. } = worker::ending(Err(Error::NoFinalStatus)) else {
            panic!("finished without the device's final status");
        };
        assert_eq!(
            summary,
            "the restore ended without the device's final status"
        );
        let Record::Failed {
            summary,
            tail,
            retryable: false,
            cause: Cause::Device(6),
        } = worker::ending(Err(Error::DeviceReportedFailure {
            status: DeviceStatus(6),
            log_tail: "Could not read data (-256). Aborting.".into(),
        }))
        else {
            panic!("finished on a failure the device reported");
        };
        assert_eq!(summary, "The device reported Disk Failure (6)");
        assert!(tail.ends_with("Aborting."));
        let Record::Failed { summary, .. } = worker::ending(Err(Error::RestoreFailed {
            status: -1,
            log_tail: "Unable to send iBEC\nUnable to place device into recovery mode".into(),
        })) else {
            panic!("finished on a failed restore");
        };
        assert_eq!(summary, "Unable to place device into recovery mode");
        let Record::Failed {
            summary,
            tail,
            retryable: true,
            cause: Cause::Restore(-11),
        } = worker::ending(Err(Error::RestoreFailed {
            status: -11,
            log_tail: "Could not read data (-256). Aborting.\nUnable to restore device".into(),
        }))
        else {
            panic!("finished on a failed restore");
        };
        assert_eq!(summary, "Could not read data (-256). Aborting.");
        assert!(tail.ends_with("Unable to restore device"));
    }

    #[test]
    fn the_agent_hears_idevicerestore_at_its_levels_and_failing_checkpoints() {
        use log::Level;
        use restorekit_sys::{LL_DEBUG, LL_ERROR, LL_INFO, LL_VERBOSE};

        let relayed = |level, line| worker::relayed(level, worker::checkpoint(line).as_ref());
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
        assert_eq!(
            worker::checkpoint(failed),
            Some(Record::Checkpoint {
                id: 4914,
                name: String::new(),
                result: Some(-1),
                noted: true,
            })
        );
        let started = r#"CHECKPOINT_JSON {"CHECKPOINT_ID":1567,"CHECKPOINT_NAME":"check_mounted","CHECKPOINT_RESULT":0,"CHECKPOINT_COMPLETE":false}"#;
        assert_eq!(
            worker::checkpoint(started),
            Some(Record::Checkpoint {
                id: 1567,
                name: "check_mounted".into(),
                result: None,
                noted: false,
            })
        );
        assert_eq!(worker::checkpoint("Status: Restore Finished"), None);
    }
}
