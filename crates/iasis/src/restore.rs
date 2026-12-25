//! IPSW preparation and ECID-scoped restore and revive workers.

use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, SubsecRound, TimeDelta, Utc};
use iasis_api::EraseVerdict;
use iasis_protocol::AppleMode;
use log::Level;
use restorekit::PostRestoreAction;

use crate::{
    identity::{mode_name, models::DeviceModel},
    native::Record,
    supervision::Supervision,
    watch::Watch,
};
use serde::{Deserialize, Serialize};

mod estimate;
use estimate::Estimate;
mod integrity;
use integrity::{FileStamp, Integrity};
mod progress;
pub(crate) use estimate::Timing;
pub use iasis_api::{Operation, Progress};

/// A successful firmware erase on a T2 leaves the Mac without an operating system.
pub(crate) fn restore_issue(chip: u32) -> Option<&'static str> {
    (chip == u32::from(restorekit::device::T2_CPID))
        .then_some("A T2 firmware restore erases the Mac without installing macOS.")
}

fn completion_at(seconds: f64) -> DateTime<Utc> {
    (Utc::now() + TimeDelta::seconds(seconds.max(1.0).round() as i64)).trunc_subsecs(0)
}

/// Apple checks signing for the target when the worker requests its ticket.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PreparedIpsw {
    #[serde(skip)]
    path: PathBuf,
    bytes: u64,
    modified: SystemTime,
    integrity: Integrity,
    pub product_version: String,
    pub build_version: String,
    pub product_types: Vec<String>,
    erase_hardware: HashSet<(u32, u32)>,
}

pub(crate) fn version_components(version: &str) -> Option<Vec<u32>> {
    let mut parts = version
        .split('.')
        .map(str::parse)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    while parts.last() == Some(&0) {
        parts.pop();
    }
    Some(parts)
}

impl PreparedIpsw {
    /// Read every ZIP member to verify its CRC.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::read(path.as_ref(), true)
    }

    /// The catalog SHA-256 has already verified every byte of a downloaded archive.
    pub(crate) fn open_checksummed(path: &Path) -> Result<Self> {
        Self::read(path, false)
    }

    fn read(path: &Path, check_members: bool) -> Result<Self> {
        let path = std::path::absolute(path).context("opening IPSW path")?;
        let file = File::open(&path).context("opening IPSW")?;
        let metadata = file.metadata()?;
        ensure!(metadata.is_file(), "IPSW must be a regular file");
        let modified = metadata.modified()?;
        let stamp = FileStamp::read(&file, &metadata)?;
        let mut archive = zip::ZipArchive::new(file).context("reading IPSW ZIP directory")?;
        let mut manifest = None;
        let mut names = HashSet::new();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).context("reading IPSW ZIP member")?;
            let name = entry
                .name()
                .context("reading IPSW member name")?
                .into_owned();
            ensure!(names.insert(name.clone()), "duplicate IPSW member: {name}");
            if name == "BuildManifest.plist" {
                let mut bytes = Vec::new();
                entry
                    .read_to_end(&mut bytes)
                    .context("reading BuildManifest.plist")?;
                manifest = Some(
                    plist::Value::from_reader(io::Cursor::new(bytes))
                        .context("parsing BuildManifest.plist")?,
                );
            } else if check_members {
                io::copy(&mut entry, &mut io::sink())
                    .with_context(|| format!("checking IPSW member {name}"))?;
            }
        }
        let manifest = manifest.context("IPSW has no BuildManifest.plist")?;
        let manifest = manifest
            .as_dictionary()
            .context("BuildManifest is not a dictionary")?;
        let string = |key: &str| -> Result<String> {
            manifest
                .get(key)
                .and_then(plist::Value::as_string)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .with_context(|| format!("BuildManifest has no {key}"))
        };
        let product_types = manifest
            .get("SupportedProductTypes")
            .and_then(plist::Value::as_array)
            .context("BuildManifest has no SupportedProductTypes")?
            .iter()
            .map(|value| {
                value
                    .as_string()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .context("invalid SupportedProductTypes entry")
            })
            .collect::<Result<Vec<_>>>()?;
        ensure!(!product_types.is_empty(), "IPSW supports no product types");
        let identities = manifest
            .get("BuildIdentities")
            .and_then(plist::Value::as_array)
            .filter(|identities| !identities.is_empty())
            .context("BuildManifest has no BuildIdentities")?;
        let mut erase_hardware = HashSet::new();
        for identity in identities {
            let identity = identity.as_dictionary().context("invalid BuildIdentity")?;
            let Some(info) = identity.get("Info").and_then(plist::Value::as_dictionary) else {
                continue;
            };
            let variant = info.get("Variant").and_then(plist::Value::as_string);
            // idevicerestore --erase selects this variant for the target's
            // device class and excludes the research variant.
            if variant
                .is_some_and(|s| s.contains("Erase Install (IPSW)") && !s.contains("Research"))
            {
                ensure!(
                    info.get("DeviceClass")
                        .and_then(plist::Value::as_string)
                        .is_some_and(|s| !s.is_empty()),
                    "erase BuildIdentity has no DeviceClass"
                );
                let id = |key| {
                    identity
                        .get(key)
                        .and_then(manifest_id)
                        .with_context(|| format!("erase BuildIdentity has invalid {key}"))
                };
                erase_hardware.insert((id("ApChipID")?, id("ApBoardID")?));
            }
        }
        let prepared = Self {
            path,
            bytes: metadata.len(),
            modified,
            integrity: Integrity { stamp },
            product_version: string("ProductVersion")?,
            build_version: string("ProductBuildVersion")?,
            product_types,
            erase_hardware,
        };
        prepared.check_unchanged()?;
        Ok(prepared)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn place(&mut self, path: PathBuf) {
        self.path = path;
    }

    /// Renaming a verified file can change its filesystem revision.
    pub(crate) fn record_move(&mut self, path: &Path) -> Result<()> {
        let file = File::open(path)?;
        let metadata = file.metadata()?;
        ensure!(
            metadata.len() == self.bytes && metadata.modified()? == self.modified,
            "the IPSW changed while it was being stored"
        );
        self.integrity.stamp = FileStamp::read(&file, &metadata)?;
        self.place(path.to_owned());
        Ok(())
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub(crate) fn systems(&self) -> impl Iterator<Item = &'static str> {
        self.product_types
            .iter()
            .filter_map(|kind| crate::images::system(kind))
    }

    pub(crate) fn system(&self) -> Option<&'static str> {
        let mut systems = self.systems();
        let first = systems.next()?;
        systems.all(|os| os == first).then_some(first)
    }

    pub fn erases(&self, chip: u32, board: u32) -> bool {
        self.erase_hardware.contains(&(chip, board))
            && restore_issue(chip).is_none()
            && self.systems().next().is_some()
    }

    /// Match chip and board when available, falling back to the product type.
    pub(crate) fn restores(&self, model: &DeviceModel) -> bool {
        match (model.hardware(), model.identifier()) {
            (Some((chip, board)), _) => self.erases(chip, board),
            (None, Some(identifier)) => {
                crate::images::system(identifier).is_some()
                    && self.product_types.iter().any(|kind| kind == identifier)
            }
            (None, None) => false,
        }
    }

    pub fn release(&self) -> (Option<Vec<u32>>, &str) {
        (
            version_components(&self.product_version),
            &self.build_version,
        )
    }

    pub fn check_unchanged(&self) -> Result<()> {
        self.check(true)
    }

    pub(crate) fn check_metadata(&self) -> Result<()> {
        self.check(false)
    }

    fn check(&self, full: bool) -> Result<()> {
        let file = File::open(&self.path).context("checking prepared IPSW")?;
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file()
                && metadata.len() == self.bytes
                && metadata.modified()? == self.modified
                && self.integrity.stamp.matches(&file, &metadata, full)?,
            "the IPSW changed after it was checked"
        );
        Ok(())
    }
}

fn hex_id(value: &str) -> Option<u32> {
    let digits = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
        .unwrap_or(value);
    if digits.len() > 8 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

fn manifest_id(value: &plist::Value) -> Option<u32> {
    if let Some(integer) = value.as_unsigned_integer() {
        return u32::try_from(integer).ok();
    }
    let s = value.as_string()?;
    if s.starts_with("0x") || s.starts_with("0X") {
        hex_id(s)
    } else if s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse().ok()
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    /// The initial DFU or recovery handoff failed before StartRestore.
    Handoff,
    Transport,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreState {
    Starting,
    Running,
    /// The restore service reported completion and the worker exited successfully. Boot and
    /// erase verification are separate outcomes.
    RestoreReported,
    Unconfirmed,
    Failed(Failure),
}

impl RestoreState {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::RestoreReported | Self::Failed(_) | Self::Unconfirmed
        )
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct RestoreStatus {
    pub operation: Operation,
    pub ecid: u64,
    pub state: RestoreState,
    pub erase: Option<EraseVerdict>,
    pub pid: Option<u32>,
    pub progress: Progress,
    pub estimated_completion_at: Option<DateTime<Utc>>,
    pub message: String,
    pub exit_code: Option<i32>,
}

/// Allow buffered records to drain after the worker exits.
const RECORDS_AFTER_EXIT: Duration = Duration::from_secs(2);

// The ECID stays reserved through finalization, even after USB transfers end.
type Active = Arc<Mutex<HashMap<u64, Option<Timing>>>>;

/// Run each restore in its own process. Reserve the ECID until the worker finishes.
#[derive(Clone)]
pub struct RestoreEngine {
    program: PathBuf,
    scratch: PathBuf,
    supervision: Arc<Supervision>,
    active: Active,
    changes: Arc<Watch>,
}

impl RestoreEngine {
    /// Remove scratch directories left by a previous agent before accepting new work.
    pub fn for_host(
        scratch: impl Into<PathBuf>,
        supervision: Arc<Supervision>,
        changes: Arc<Watch>,
    ) -> Self {
        let scratch = scratch.into();
        for entry in fs::read_dir(&scratch).into_iter().flatten().flatten() {
            let path = entry.path();
            let removed = if path.is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
            if let Err(error) = removed {
                log::warn!("{}: {error}", path.display());
            }
        }
        Self {
            supervision,
            changes,
            ..Self::with(crate::native::program().unwrap_or_default(), scratch)
        }
    }

    fn with(program: PathBuf, scratch: impl Into<PathBuf>) -> Self {
        Self {
            program,
            scratch: scratch.into(),
            supervision: Arc::default(),
            active: Arc::default(),
            changes: Arc::default(),
        }
    }

    pub fn starts_from(mode: AppleMode) -> bool {
        matches!(
            mode,
            AppleMode::Dfu | AppleMode::KisDfu | AppleMode::Recovery
        )
    }

    /// Request recovery through usbmuxd. The host must be trusted or supervised. Return false
    /// while the device is still enumerating.
    pub fn request_recovery(&self, ecid: u64) -> Result<bool> {
        let supervisor = self.supervision.supervisor()?;
        match restorekit::recovery::enter(ecid, supervisor.as_deref()) {
            Ok(()) => Ok(true),
            Err(restorekit::Error::RunningDeviceNotFound(_)) => Ok(false),
            Err(error) => Err(anyhow::anyhow!("{error}")),
        }
    }

    /// Start the selected worker. Dropping the handle leaves the restore running.
    pub(crate) fn start(
        &self,
        ipsw: &PreparedIpsw,
        timing: Timing,
        ecid: u64,
        mode: AppleMode,
        after: PostRestoreAction,
    ) -> Result<Worker> {
        ensure!(
            ecid != 0,
            "A verified device ECID is required to start a restore"
        );
        ensure!(
            Self::starts_from(mode),
            "The device is in {} mode. Put it in DFU or recovery to start a restore.",
            mode_name(mode)
        );
        ipsw.check_unchanged()?;
        fs::create_dir_all(&self.scratch).context("creating the restore scratch directory")?;
        let scratch = self.scratch.canonicalize()?;
        let directory = tempfile::Builder::new()
            .prefix(&format!("{ecid:016x}-"))
            .tempdir_in(&scratch)
            .context("preparing temporary storage for the restore")?;
        let operation = timing.operation;
        let worker = Worker::reserve(ecid, timing, &self.active)?;
        let mut command =
            crate::native::worker_command(&self.program, operation, after, ecid, ipsw.path());
        command.current_dir(directory.path());
        log::info!(
            "{ecid:#X}: starting the {operation} from {} with {} ({})",
            mode_name(mode),
            ipsw.product_version,
            ipsw.build_version
        );
        let running = worker.clone();
        let changes = self.changes.clone();
        let spawn = thread::Builder::new()
            .name(format!("restore-{ecid:x}"))
            .spawn(move || {
                let _awake = crate::awake::hold(&format!("{operation:?} of {ecid:#X}"));
                let (state, message) =
                    run_worker(command, &running, &changes).unwrap_or_else(|error| {
                        let state = if running.status.lock().unwrap().pid.is_some() {
                            RestoreState::Unconfirmed
                        } else {
                            RestoreState::Failed(Failure::Other)
                        };
                        (state, format!("{error:#}"))
                    });
                let (level, outcome) = match state {
                    RestoreState::RestoreReported => (Level::Info, "reported success"),
                    RestoreState::Failed(Failure::Handoff) => (Level::Warn, "handoff failed"),
                    RestoreState::Unconfirmed => (Level::Error, "has no confirmed result"),
                    _ => (Level::Error, "failed"),
                };
                log::log!(level, "{ecid:#X}: {operation} {outcome}: {message}");
                // Release the ECID and scratch directory before publishing the result.
                drop(directory);
                let mut status = running.status.lock().unwrap();
                running.active.lock().unwrap().remove(&ecid);
                status.estimated_completion_at = None;
                if state == RestoreState::RestoreReported {
                    status.progress = Progress {
                        name: "Complete".into(),
                        percent: 100,
                    };
                }
                (status.state, status.message) = (state, message);
                drop(status);
                changes.changed();
            });
        if let Err(error) = spawn {
            self.active.lock().unwrap().remove(&ecid);
            bail!("Couldn't start the {operation} for {ecid:#X}: {error}");
        }
        Ok(worker)
    }
}

#[derive(Clone)]
pub struct Worker {
    status: Arc<Mutex<RestoreStatus>>,
    active: Active,
    started: DateTime<Utc>,
}

impl Worker {
    fn reserve(ecid: u64, timing: Timing, active: &Active) -> Result<Self> {
        let operation = timing.operation;
        {
            let mut active = active.lock().unwrap();
            let std::collections::hash_map::Entry::Vacant(slot) = active.entry(ecid) else {
                bail!("ECID {ecid:#X} already has an active restore");
            };
            slot.insert(Some(timing));
        }
        let status = Arc::new(Mutex::new(RestoreStatus {
            operation,
            ecid,
            state: RestoreState::Starting,
            erase: None,
            pid: None,
            progress: progress::starting(),
            estimated_completion_at: None,
            message: String::new(),
            exit_code: None,
        }));
        Ok(Self {
            status,
            active: active.clone(),
            started: Utc::now().trunc_subsecs(0),
        })
    }

    // Until this worker measures its own rate, other workers may join or leave.
    fn initial(&self, ecid: u64) -> Option<DateTime<Utc>> {
        let active = self.active.lock().unwrap();
        let timing = active.get(&ecid)?.as_ref()?;
        let peers = active
            .iter()
            .filter(|&(&id, _)| id != ecid)
            .filter_map(|(_, t)| t.as_ref());
        Some(self.started + timing.initial(peers))
    }

    pub fn status(&self) -> RestoreStatus {
        let mut status = self.status.lock().unwrap().clone();
        if status.state == RestoreState::Running && status.estimated_completion_at.is_none() {
            status.estimated_completion_at = self.initial(status.ecid);
        }
        status
    }
}

/// Keep the worker in a process group or Windows job object. Its stdin closes when the agent
/// exits.
fn run_worker(
    mut command: Command,
    worker: &Worker,
    changes: &Arc<Watch>,
) -> Result<(RestoreState, String)> {
    use process_wrap::std::*;

    // The multiplexer serves this restore until its worker exits.
    let mux = crate::native::mux::lease(&mut command).context("reaching the USB multiplexer")?;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut command = CommandWrap::from(command);
    #[cfg(unix)]
    command.wrap(ProcessGroup::leader());
    #[cfg(windows)]
    command.wrap(JobObject);
    command.wrap(KillOnDrop);
    let mut child = command.spawn().context("Couldn't start the worker")?;
    let status = &worker.status;
    let (ecid, timing) = {
        let mut status = status.lock().unwrap();
        let mut active = worker.active.lock().unwrap();
        let timing = active
            .get_mut(&status.ecid)
            .and_then(Option::as_mut)
            .expect("reserved until transfers finish");
        timing.apple_devices = mux.uses_apple_devices();
        status.pid = Some(child.id());
        status.state = RestoreState::Running;
        (status.ecid, timing.clone())
    };
    let estimate = Estimate::new(timing, worker.active.clone());
    changes.changed();
    let _stdin = child.stdin().take();
    let stdout = child.stdout().take().context("opening restore progress")?;
    let stderr = child.stderr().take().context("opening the restore log")?;
    thread::spawn(move || log_lines(stderr, ecid));
    let (ended, records) = mpsc::channel();
    let terminal = Arc::new(Mutex::new(None));
    {
        let (worker, changes, terminal) = (worker.clone(), changes.clone(), terminal.clone());
        thread::spawn(move || {
            follow_records(stdout, &worker, &changes, &terminal, estimate);
            let _ = ended.send(());
        });
    }
    let exit = child
        .wait()
        .context("Waiting for the operation to finish")?;
    // Drain pending records before interpreting the exit code.
    let _ = records.recv_timeout(RECORDS_AFTER_EXIT);
    status.lock().unwrap().exit_code = exit.code();
    Ok(match terminal.lock().unwrap().take() {
        Some(Record::Finished) if exit.success() => {
            (RestoreState::RestoreReported, "Complete".into())
        }
        Some(Record::Failed {
            summary,
            tail,
            kind,
        }) => {
            if tail != summary {
                log::warn!("{ecid:#X}: {tail}");
            }
            (RestoreState::Failed(kind), summary)
        }
        ended => {
            // A worker can still fail after it reports success.
            let when = match ended {
                Some(Record::Finished) => "after it reported success",
                _ => "without a result",
            };
            log::warn!("{ecid:#X}: the worker ended {when} ({exit})");
            (
                RestoreState::Unconfirmed,
                "Check the device before trying again.".into(),
            )
        }
    })
}

fn follow_records(
    input: impl Read,
    worker: &Worker,
    changes: &Watch,
    terminal: &Mutex<Option<Record>>,
    mut estimate: Estimate,
) {
    let mut forecast = None;
    let status = &worker.status;
    let ecid = status.lock().unwrap().ecid;
    let mut last_step = None;
    let mut last_operation = None;
    for line in BufReader::new(input).lines() {
        let Ok(line) = line else {
            return;
        };
        let record = match serde_json::from_str::<Record>(&line) {
            Ok(record) => record,
            Err(error) => {
                log::warn!("{ecid:#X}: unreadable worker record {line:?}: {error}");
                continue;
            }
        };
        let now = Instant::now();
        let mut state = status.lock().unwrap();
        if state.state.is_terminal() {
            return;
        }
        let transferring = estimate.transferring();
        let before = state.progress.clone();
        let previous_estimate = state.estimated_completion_at;
        let remaining = match record {
            Record::Step {
                step,
                name,
                progress: fraction,
            } => {
                if !(0.0..=1.0).contains(&fraction) || last_step == Some((step, fraction)) {
                    continue;
                }
                last_step = Some((step, fraction));
                // Reservations affect the opening estimate. Only count a peer
                // against measured throughput once its filesystem starts.
                if step == restorekit::restore::FILESYSTEM_STREAM_STEP
                    && fraction == 0.0
                    && let Some(Some(timing)) = worker.active.lock().unwrap().get_mut(&ecid)
                {
                    timing.uploading = true;
                }
                state.progress.name = progress::caption(&name);
                estimate.step(step, fraction, now)
            }
            Record::DeviceOperation { code, name } => {
                if last_operation == Some(code) {
                    continue;
                }
                log::info!("{ecid:#X}: device operation {code}: {name}");
                last_operation = Some(code);
                estimate.device_operation(code)
            }
            Record::Obliteration(erase) => {
                match &erase {
                    EraseVerdict::Confirmed { evidence } => {
                        log::info!("{ecid:#X}: erase confirmed: {evidence}");
                    }
                    EraseVerdict::Failed { .. } => log::error!("{ecid:#X}: {erase}"),
                    EraseVerdict::Unconfirmed => log::info!("{ecid:#X}: {erase}"),
                }
                state.erase = Some(erase);
                changes.changed();
                continue;
            }
            Record::Finished | Record::Failed { .. } => {
                *terminal.lock().unwrap() = Some(record);
                continue;
            }
        };
        if transferring
            && !estimate.transferring()
            && let Some(slot) = worker.active.lock().unwrap().get_mut(&ecid)
        {
            *slot = None;
        }
        let observed_at = Utc::now();
        if let Some(left) = remaining {
            forecast = Some(completion_at(left));
        }
        state.estimated_completion_at = forecast.map(|at| finishing_deadline(at, observed_at));
        if let Some(finish) = state
            .estimated_completion_at
            .or_else(|| worker.initial(ecid))
        {
            progress::advance(
                &mut state.progress,
                now - estimate.start,
                finish,
                observed_at,
            );
        }
        let moved = state.progress != before || previous_estimate != state.estimated_completion_at;
        drop(state);
        if moved {
            changes.changed();
        }
    }
}

// Activity near the predicted finish can use up to 15 seconds of allowance.
fn finishing_deadline(forecast: DateTime<Utc>, observed: DateTime<Utc>) -> DateTime<Utc> {
    let allowance = TimeDelta::seconds(15);
    forecast.max(observed.trunc_subsecs(0).min(forecast) + allowance)
}

/// Tag each child diagnostic with its target ECID.
fn log_lines(input: impl Read, ecid: u64) {
    let mut input = BufReader::new(input);
    let mut line = Vec::new();
    while input
        .read_until(b'\n', &mut line)
        .is_ok_and(|read| read > 0)
    {
        let text = String::from_utf8_lossy(&line);
        let text = text.trim();
        if !text.is_empty() {
            let (level, text) = crate::logging::read(text);
            log::log!(level, "{ecid:#X}: {text}");
        }
        line.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::Duration;
    #[cfg(unix)]
    use std::time::Instant;
    use zip::{ZipWriter, write::SimpleFileOptions};

    const MANIFEST: &str = r#"<?xml version="1.0"?><plist version="1.0"><dict>
        <key>ProductVersion</key><string>26.0</string>
        <key>ProductBuildVersion</key><string>25A354</string>
        <key>SupportedProductTypes</key><array><string>Macmini9,1</string></array>
        <key>BuildIdentities</key><array><dict>
            <key>ApChipID</key><string>0x8103</string>
            <key>ApBoardID</key><integer>34</integer>
            <key>Info</key><dict>
                <key>DeviceClass</key><string>j274ap</string>
                <key>Variant</key><string>Customer Erase Install (IPSW)</string>
            </dict>
        </dict></array>
        </dict></plist>"#;

    #[cfg(unix)]
    fn native(program: impl Into<PathBuf>, scratch: impl Into<PathBuf>) -> RestoreEngine {
        RestoreEngine::with(program.into(), scratch)
    }

    #[cfg(unix)]
    fn cleared(scratch: &Path) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while fs::read_dir(scratch)
            .unwrap()
            .flatten()
            .any(|entry| entry.path().is_dir())
        {
            assert!(Instant::now() < deadline, "a worker's directory stayed");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn archive(path: &Path, manifest: Option<&str>) {
        let mut zip = ZipWriter::new(File::create(path).unwrap());
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        if let Some(manifest) = manifest {
            zip.start_file("BuildManifest.plist", options).unwrap();
            zip.write_all(manifest.as_bytes()).unwrap();
        }
        zip.start_file("payload.dmg", options).unwrap();
        zip.write_all(b"fixture payload").unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn preparation_requires_manifest_and_valid_payload_crc() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("local.ipsw");
        archive(&path, Some(MANIFEST));
        let ready = PreparedIpsw::open(&path).unwrap();
        assert_eq!(ready.product_types, ["Macmini9,1"]);
        assert_eq!(ready.build_version, "25A354");
        assert!(ready.path().is_absolute());
        let mut bytes = fs::read(&path).unwrap();
        let offset = bytes
            .windows(15)
            .position(|value| value == b"fixture payload")
            .unwrap();
        bytes[offset] ^= 1;
        fs::write(&path, bytes).unwrap();
        // The changed payload has the same length and modification time.
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(ready.modified)
            .unwrap();
        assert!(PreparedIpsw::open(&path).is_err());
        assert!(ready.check_unchanged().is_err());
        archive(&path, None);
        assert!(PreparedIpsw::open(&path).is_err());
        archive(&path, Some("<plist><dict/></plist>"));
        assert!(PreparedIpsw::open(&path).is_err());
    }

    #[test]
    fn ordinary_dfu_matches_one_archive_by_chip_and_board_in_the_same_erase_identity() {
        let temp = tempfile::tempdir().unwrap();
        let prepare = |name: &str, manifest: &str| {
            let path = temp.path().join(name);
            archive(&path, Some(manifest));
            PreparedIpsw::open(path).unwrap()
        };
        let update = prepare(
            "update.ipsw",
            &MANIFEST.replace("Erase Install", "Upgrade Install"),
        );
        let research = prepare("research.ipsw", &MANIFEST.replace("Customer", "Research"));
        let other_chip = prepare("other-chip.ipsw", &MANIFEST.replace("0x8103", "0x8027"));
        let other_board = prepare(
            "other-board.ipsw",
            &MANIFEST.replace("<integer>34", "<integer>0"),
        );
        let images = [
            update,
            research,
            other_chip,
            other_board,
            prepare("matching.ipsw", MANIFEST),
        ];
        let model = DeviceModel::of(None, Some((0x8103, 0x22)));
        let restoring: Vec<_> = images.iter().map(|image| image.restores(&model)).collect();
        assert_eq!(restoring, [false, false, false, false, true]);
        assert!(images[3].restores(&DeviceModel::of(None, Some((0x8103, 0)))));
        let kind = images[4].product_types[0].clone();
        assert!(images[4].restores(&DeviceModel::of(Some(&kind), None)));
        assert!(!images[4].restores(&DeviceModel::of(Some("Mac99,9"), None)));
        assert!(!images[4].restores(&DeviceModel::of(None, None)));
        assert!(!images[4].restores(&DeviceModel::of(Some(&kind), Some((0x8027, 0x22)))));
    }

    #[cfg(unix)]
    fn executable(temp: &Path, body: &str) -> PathBuf {
        executable_named(temp, "process-fixture", body)
    }

    #[cfg(unix)]
    /// Use a child process to write the executable. Concurrent forks can inherit an open
    /// writer and cause ETXTBSY on Linux.
    fn executable_named(temp: &Path, name: &str, body: &str) -> PathBuf {
        let path = temp.join(name);
        let mut writer = Command::new("sh")
            .args(["-c", r#"cat > "$0" && chmod 700 "$0""#])
            .arg(&path)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut script = writer.stdin.take().unwrap();
        write!(script, "#!/bin/sh\nset -eu\n{body}\n").unwrap();
        drop(script);
        assert!(writer.wait().unwrap().success());
        path
    }

    #[cfg(unix)]
    fn finish(worker: &Worker) -> RestoreStatus {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let status = worker.status();
            if status.state.is_terminal() {
                return status;
            }
            assert!(Instant::now() < deadline, "restore process test timed out");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[cfg(unix)]
    const FINISHED: &str = r#"{"record":"finished"}"#;

    fn mac(operation: Operation) -> Timing {
        Timing::new(operation, true, 0x8142, None)
    }

    #[test]
    #[cfg(unix)]
    fn an_engine_restores_from_dfu_or_recovery_and_gives_each_worker_its_operation_and_ending() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("image.ipsw");
        archive(&path, Some(MANIFEST));
        let ipsw = PreparedIpsw::open(&path).unwrap();
        let program = executable(
            temp.path(),
            &format!(r#"printf '%s\n' "$2 $5" > "../operation-$3"; echo '{FINISHED}'"#),
        );
        let scratch = temp.path().join("scratch");
        let engine = native(program, &scratch);
        assert!(
            engine
                .start(
                    &ipsw,
                    mac(Operation::Revive),
                    0x31,
                    AppleMode::Booted,
                    PostRestoreAction::Reboot,
                )
                .is_err()
        );
        assert!(
            engine
                .start(
                    &ipsw,
                    mac(Operation::Restore),
                    0,
                    AppleMode::Dfu,
                    PostRestoreAction::Reboot,
                )
                .is_err()
        );
        for (ecid, operation, after, expected) in [
            (
                0x31,
                Operation::Restore,
                PostRestoreAction::Shutdown,
                "erase shutdown",
            ),
            (
                0x32,
                Operation::Revive,
                PostRestoreAction::Reboot,
                "revive reboot",
            ),
        ] {
            let job = finish(
                &engine
                    .start(&ipsw, mac(operation), ecid, AppleMode::KisDfu, after)
                    .unwrap(),
            );
            assert_eq!(job.state, RestoreState::RestoreReported, "{}", job.message);
            assert_eq!(job.operation, operation);
            assert_eq!(
                fs::read_to_string(scratch.join(format!("operation-{ecid:016x}"))).unwrap(),
                format!("{expected}\n")
            );
            cleared(&scratch);
        }
    }

    #[test]
    #[cfg(unix)]
    fn a_changed_image_starts_nothing_and_each_worker_gets_its_image() {
        let temp = tempfile::tempdir().unwrap();
        let prepare = |name| {
            let path = temp.path().join(name);
            archive(&path, Some(MANIFEST));
            PreparedIpsw::open(path).unwrap()
        };
        let first = prepare("one.ipsw");
        let changed = prepare("two.ipsw");
        let program = executable(
            temp.path(),
            &format!(r#"printf '%s\n' "$3" "$4" > "../selection-$3"; echo '{FINISHED}'"#),
        );
        let scratch = temp.path().join("scratch");
        let engine = native(program, &scratch);
        fs::remove_file(changed.path()).unwrap();
        assert!(
            engine
                .start(
                    &changed,
                    mac(Operation::Restore),
                    2,
                    AppleMode::Dfu,
                    PostRestoreAction::Reboot,
                )
                .is_err()
        );
        assert!(!scratch.exists());
        let second = prepare("two.ipsw");
        for (ipsw, ecid) in [(&first, 1), (&second, 2)] {
            let status = finish(
                &engine
                    .start(
                        ipsw,
                        mac(Operation::Restore),
                        ecid,
                        AppleMode::Dfu,
                        PostRestoreAction::Reboot,
                    )
                    .unwrap(),
            );
            assert_eq!(status.exit_code, Some(0), "{}", status.message);
            assert_eq!(
                fs::read_to_string(scratch.join(format!("selection-{ecid:016x}"))).unwrap(),
                format!("{ecid:016x}\n{}\n", ipsw.path().display())
            );
        }
    }

    #[test]
    #[cfg(unix)]
    fn five_processes_run_together_and_drain_both_streams() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("shared.ipsw");
        archive(&path, Some(MANIFEST));
        let ipsw = PreparedIpsw::open(&path).unwrap();
        let program = executable(
            temp.path(),
            &format!(
                r#"
ecid="$3"
root="$(dirname "$PWD")"
touch "$root/ready-$ecid"
attempt=0
while :; do
    set -- "$root"/ready-*
    [ "$#" -eq 5 ] && break
    attempt=$((attempt + 1))
    [ "$attempt" -lt 500 ] || exit 9
    sleep 0.01
done
printf '%s\n' '{{"record":"step","step":2,"name":"uploading filesystem","progress":0.5}}'
dd if=/dev/zero bs=1024 count=128 >&2 2>/dev/null
printf '\nworker stderr drained\n' >&2
printf '%s\n' '{FINISHED}'
"#
            ),
        );
        let scratch = temp.path().join("scratch");
        let engine = native(program, &scratch);
        let start = |ecid| {
            engine.start(
                &ipsw,
                mac(Operation::Restore),
                ecid,
                AppleMode::Dfu,
                PostRestoreAction::Reboot,
            )
        };
        let before = Utc::now().timestamp();
        let first = start(1).unwrap();
        assert!(start(1).is_err());
        // The first process cannot report any progress until the other four start.
        engine
            .changes
            .wait(0, Some(Instant::now() + Duration::from_secs(5)));
        let running = first.status();
        assert_eq!(running.state, RestoreState::Running);
        assert_eq!(running.progress.percent, 0);
        let finish_at = running.estimated_completion_at.unwrap().timestamp();
        assert!((before + 300..=Utc::now().timestamp() + 300).contains(&finish_at));
        let workers: Vec<_> = [first]
            .into_iter()
            .chain((2..=5).map(|ecid| start(ecid).unwrap()))
            .collect();
        for worker in &workers {
            let status = finish(worker);
            assert_eq!(
                status.state,
                RestoreState::RestoreReported,
                "{}",
                status.message
            );
            assert_eq!(status.exit_code, Some(0));
            assert_eq!(status.progress.percent, 100);
            assert!(status.estimated_completion_at.is_none());
        }
        cleared(&scratch);
    }

    #[test]
    fn repeated_activity_cannot_keep_an_overdue_countdown_alive() {
        let forecast = DateTime::from_timestamp_secs(100).unwrap();
        let at = |s| DateTime::from_timestamp_secs(s).unwrap();
        assert_eq!(finishing_deadline(forecast, at(50)), forecast);
        assert_eq!(finishing_deadline(forecast, at(95)), at(110));
        assert_eq!(finishing_deadline(forecast, at(200)), at(115));
    }

    #[test]
    fn a_separate_retry_sees_the_other_workers_and_leaves_when_transfers_end() {
        let usb = crate::dfu::tests::snapshot();
        let timing = Timing::new(Operation::Restore, true, 0x8103, Some(&usb));
        let active = Active::default();
        let start = |id| {
            let worker = Worker::reserve(id, timing.clone(), &active).unwrap();
            worker.status.lock().unwrap().state = RestoreState::Running;
            worker
        };
        let minutes =
            |w: &Worker| (w.status().estimated_completion_at.unwrap() - w.started).num_minutes();
        let first = start(1);
        let solo = minutes(&first);
        let _others = [2, 3, 4, 5].map(start);
        assert_eq!(minutes(&first), solo + 4 * 8);
        active.lock().unwrap().remove(&2);
        assert_eq!(minutes(&first), solo + 3 * 8);
        let retry = start(2);
        assert_eq!(minutes(&retry), solo + 4 * 8);
        let uploading = || active.lock().unwrap()[&2].as_ref().unwrap().uploading;
        assert!(!uploading());
        let records = format!(
            r#"{{"record":"step","step":{},"name":"uploading filesystem","progress":0.0}}
{{"record":"device_operation","code":25,"name":"modifying persistent boot-args"}}
{{"record":"step","step":7,"name":"uploading image","progress":0.01}}"#,
            restorekit::restore::FILESYSTEM_STREAM_STEP
        );
        follow_records(
            records.as_bytes(),
            &retry,
            &Watch::default(),
            &Mutex::new(None),
            Estimate::new(timing.clone(), active.clone()),
        );
        assert!(uploading());
        assert_eq!(minutes(&first), solo + 4 * 8); // The second BaseSystem still competes.
        let mut estimate = Estimate::new(timing.clone(), active.clone());
        estimate.device_operation(25);
        estimate.step(
            restorekit_sys::RESTORE_STEP_UPLOAD_IMG as u32,
            0.01,
            Instant::now() - Duration::from_secs(55),
        );
        let end = br#"{"record":"step","step":7,"name":"uploading image","progress":1.0}"#;
        follow_records(
            &end[..],
            &retry,
            &Watch::default(),
            &Mutex::new(None),
            estimate,
        );
        assert_eq!(minutes(&first), solo + 3 * 8);
        assert!(Worker::reserve(2, timing, &active).is_err());
        assert_eq!(retry.status().state, RestoreState::Running);
        assert!(retry.status().progress.percent < 100);
    }

    #[test]
    fn a_stalled_worker_leaves_its_erase_evidence_in_the_job_before_exit() {
        use crate::{identity::TargetTracker, job::Run};
        use iasis_api::StepState;
        use iasis_protocol::Port;

        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("1.json");
        let tracker = TargetTracker {
            hub_serial: 1,
            port: Port::ALL[0],
            ecid: 1,
        };
        let run = Run::restore(&tracker, 1, Operation::Restore, None, Default::default());
        run.assign(1, path.clone(), Arc::default()).unwrap();
        run.start();

        let timing = mac(Operation::Restore);
        let worker = Worker::reserve(1, timing.clone(), &Active::default()).unwrap();
        worker.status.lock().unwrap().state = RestoreState::Running;
        let estimate = Estimate::new(timing, worker.active.clone());
        let changes = Watch::default();
        thread::scope(|scope| {
            let (input, mut output) = std::io::pipe().unwrap();
            scope.spawn(|| follow_records(input, &worker, &changes, &Mutex::new(None), estimate));
            let mut seen = changes.count();
            for verdict in [
                EraseVerdict::Confirmed {
                    evidence: "result=0".into(),
                },
                EraseVerdict::Failed {
                    evidence: "result=-1".into(),
                },
            ] {
                let record = Record::Obliteration(verdict.clone());
                writeln!(output, "{}", serde_json::to_string(&record).unwrap()).unwrap();
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                let next = changes.wait(seen, Some(deadline));
                assert_ne!(next, seen);
                seen = next;
                run.observe_worker(&worker.status());
                let saved = Run::reopen(1, &path, Arc::default()).unwrap();
                assert!(!saved.snapshot().installed());
                assert_eq!(saved.snapshot().steps[0].erase.as_ref(), Some(&verdict));
            }
            // No terminal record. The pipe stays open through recovery.
            let recovered = Run::reopen(1, &path, Arc::default()).unwrap();
            recovered.interrupt();
            let step = &recovered.snapshot().steps[0];
            assert_eq!(step.state, StepState::Unconfirmed);
            assert!(matches!(step.erase, Some(EraseVerdict::Failed { .. })));
        });
    }

    #[test]
    fn a_device_milestone_updates_the_forecast_without_completing_the_installation() {
        let timing = mac(Operation::Restore);
        let worker = Worker::reserve(1, timing.clone(), &Active::default()).unwrap();
        worker.status.lock().unwrap().state = RestoreState::Running;
        let records = br#"{"record":"step","step":3,"name":"verifying filesystem","progress":1.0}
{"record":"device_operation","code":25,"name":"modifying persistent boot-args"}"#;
        let before = Utc::now().timestamp();
        follow_records(
            &records[..],
            &worker,
            &Watch::default(),
            &Mutex::new(None),
            Estimate::new(timing, worker.active.clone()),
        );
        let status = worker.status();
        assert_eq!(status.progress.name, "Verifying filesystem");
        assert!(status.progress.percent < 100);
        let finish = status.estimated_completion_at.unwrap();
        assert_eq!(finish.timestamp_subsec_nanos(), 0);
        assert!((before + 40..=Utc::now().timestamp() + 40).contains(&finish.timestamp()));
    }

    #[test]
    #[cfg(unix)]
    fn a_job_ends_with_its_workers_terminal_record_and_exit() {
        let temp = tempfile::tempdir().unwrap();
        let program = executable(
            temp.path(),
            &format!(
                r#"
if [ "$1" = handoff ]; then
    echo '{{"record":"failed","summary":"USB disconnected","tail":"USB disconnected","kind":"handoff"}}'
    exit 1
fi
printf '%s\n' '{{"record":"step","step":2,"name":"uploading filesystem","progress":0.5}}' '{{"record":"step","step":7,"name":"uploading image","progress":1.0}}'
echo '{{"record":"device_operation","code":25,"name":"modifying persistent boot-args"}}'
case "$1" in
    confirmed) echo '{{"record":"obliteration","status":"failed","evidence":"result=-1"}}'; echo '{FINISHED}' ;;
    diagnostic) echo '{FINISHED}' >&2 ;;
    exit) echo '{FINISHED}'; exit 1 ;;
    failed) echo '{{"record":"obliteration","status":"confirmed","evidence":"result=0"}}'; echo '{{"record":"failed","summary":"Unable to send filesystem","tail":"restore failed","kind":"transport"}}'; exit 1 ;;
    silent) exit 0 ;;
esac
"#
            ),
        );
        for (arg, expected, reason) in [
            ("confirmed", RestoreState::RestoreReported, None),
            ("diagnostic", RestoreState::Unconfirmed, None),
            ("exit", RestoreState::Unconfirmed, None),
            (
                "handoff",
                RestoreState::Failed(Failure::Handoff),
                Some("USB disconnected"),
            ),
            (
                "failed",
                RestoreState::Failed(Failure::Transport),
                Some("Unable to send filesystem"),
            ),
            ("silent", RestoreState::Unconfirmed, None),
        ] {
            let mut cmd = Command::new(&program);
            cmd.arg(arg);
            let timing = mac(Operation::Restore);
            let worker = Worker::reserve(1, timing, &Active::default()).unwrap();
            let (state, said) = run_worker(cmd, &worker, &Arc::default()).unwrap();
            let status = worker.status();
            assert_eq!(state, expected, "{arg}");
            assert_eq!(
                status.erase,
                match arg {
                    "confirmed" => Some(EraseVerdict::Failed {
                        evidence: "result=-1".into()
                    }),
                    "failed" => Some(EraseVerdict::Confirmed {
                        evidence: "result=0".into()
                    }),
                    _ => None,
                },
                "{arg}"
            );
            if arg != "handoff" {
                assert_eq!(status.progress.name, "Uploading image", "{arg}");
            }
            if let Some(reason) = reason {
                assert!(said.contains(reason), "{arg}: {said}");
            }
        }
    }

    #[test]
    #[cfg(unix)]
    fn a_worker_that_cannot_start_fails_its_own_job() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("shared.ipsw");
        archive(&path, Some(MANIFEST));
        let ipsw = PreparedIpsw::open(&path).unwrap();
        let plain = temp.path().join("not-executable");
        fs::write(&plain, "").unwrap();
        for program in [temp.path().join("missing"), plain] {
            let engine = native(program, temp.path().join("scratch"));
            let status = finish(
                &engine
                    .start(
                        &ipsw,
                        mac(Operation::Restore),
                        1,
                        AppleMode::Dfu,
                        PostRestoreAction::Reboot,
                    )
                    .unwrap(),
            );
            assert_eq!(status.state, RestoreState::Failed(Failure::Other));
            assert_eq!(status.pid, None);
        }
    }

    #[test]
    #[cfg(unix)]
    fn a_job_ends_at_its_workers_exit_while_another_process_holds_its_output() {
        let temp = tempfile::tempdir().unwrap();
        // Simulate a worker child inheriting its parent's stdout.
        let program = executable(temp.path(), &format!("echo '{FINISHED}'; sleep 30 &"));
        let timing = mac(Operation::Restore);
        let worker = Worker::reserve(1, timing, &Active::default()).unwrap();
        let started = Instant::now();
        let (state, _) = run_worker(Command::new(&program), &worker, &Arc::default()).unwrap();
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(state, RestoreState::RestoreReported);
    }
}
