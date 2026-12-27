//! Host service for hub sessions, restore jobs and the local client socket.

mod power;

use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use iasis_api::{
    Diagnostics, HubView, JobRecord, Operation, Planned, PowerPolicy, Reply, Request,
    RestoreOptions, Selection, SetupOptions, State, Submission, Target,
};
use iasis_protocol::{
    ButtonEvent, CommandError, CommandResult, PORT_COUNT, PolicyChange, Port, PortAction, Preset,
    PresetChange, Presets, RestoreSelection, Status,
};
use nusb::DeviceInfo;
use secrecy::SecretString;
use zeroize::{Zeroize, Zeroizing};

use crate::{
    Hub,
    history::{self, report::HubNow},
    home::Home,
    host::{CommandKind, CommandPort, Link, Work},
    identity::{TargetTracker, models::Models},
    images::{Choice, Network, Store},
    inventory::Inventory,
    job::{self, PortWork, Run},
    logging::hub_port,
    parse_serial,
    restore::RestoreEngine,
    topology::{Functions, Snapshot},
    update, view,
    watch::Watch,
};

/// Retry interval for a hub claimed by another session.
const RETRY: Duration = Duration::from_secs(2);
#[cfg(windows)]
const PREREQUISITES: Duration = Duration::from_secs(5);
/// Each 512-byte UF2 block carries 256 bytes of the 2 MB flash image.
const UF2_BYTES: u64 = 4 << 20;
/// A Restore hold can't offer the release choice the apps show, so it restores from a signed
/// local image when there is one. This isn't a restore setting.
const HOLD_RELEASE: Choice = Choice::Newest { latest: false };

pub struct Options {
    pub serial: Option<u64>,
}

/// A physical hub can reconnect while its jobs are still running.
pub(crate) struct Attendance {
    /// The hub's own USB devices, with which of them this computer last listed.
    listed: Mutex<(Functions, [Option<bool>; 3])>,
    pub(crate) work: Arc<Work>,
    link: Mutex<Option<Arc<Link>>>,
    notice: Mutex<Option<String>>,
    outdated: Mutex<Option<iasis_protocol::Info>>,
    present: AtomicBool,
    /// A lease timeout during sleep doesn't imply a USB disconnect.
    disconnects: AtomicU64,
}

impl Attendance {
    fn new(serial: u64, changes: Arc<Watch>) -> Self {
        Self {
            listed: Mutex::default(),
            work: Arc::new(Work::new(serial, changes)),
            link: Mutex::default(),
            notice: Mutex::default(),
            outdated: Mutex::default(),
            present: AtomicBool::new(false),
            disconnects: AtomicU64::new(0),
        }
    }

    pub(crate) fn link(&self) -> Option<Arc<Link>> {
        self.link
            .lock()
            .unwrap()
            .clone()
            .filter(|link| link.alive())
    }

    /// Confirmation can beat the tunnel's first DFU report. Borrow an idle
    /// interface for discovery without stopping a peer's active tunnel.
    #[cfg(target_os = "linux")]
    fn probe_debug_usb(&self, snapshot: &mut Snapshot, mut missing: u8) -> u8 {
        for port in Port::ALL {
            let bit = 1 << port.index();
            if missing & bit != 0 && snapshot.target(port).is_some_and(|d| d.is_debug_usb()) {
                missing &= !bit;
                if let Some(_held) = self.work.tunnel(port) {
                    snapshot.query_port_identity(port);
                }
            }
        }
        missing
    }

    /// Admission holds the reservation lock, but a tunnel may still own the interface.
    #[cfg(target_os = "linux")]
    fn verify_idle_kis(
        &self,
        status: &iasis_protocol::Status,
        snapshot: &Snapshot,
        port: Port,
        ecid: u64,
    ) -> Result<()> {
        let Some(device) = snapshot.target(port).filter(|d| d.is_debug_usb()) else {
            return Ok(());
        };
        self.work.ports.lock().unwrap()[port.index()].require_idle(port)?;
        let state = &status.ports[port.index()];
        ensure!(!state.operating(), "The device is busy");
        let link = self.link().context("The hub disconnected")?;
        ensure!(
            status.host.is_some_and(|host| host.id == link.session()),
            "The hub reconnected"
        );
        let _taken = self.work.take(port)?;
        link.verify_kis(port, state.generation, device, ecid)
    }

    pub(crate) fn disconnects(&self) -> u64 {
        self.disconnects.load(Ordering::Relaxed)
    }

    fn set_present(&self, present: bool) -> bool {
        if self.present.swap(present, Ordering::Relaxed) == present {
            return false;
        }
        if !present {
            self.disconnects.fetch_add(1, Ordering::Relaxed);
        }
        true
    }

    /// Log which of the hub's USB devices this computer lists. One can go while another
    /// stays, and that doesn't show why.
    fn log_usb(&self, inventory: &Inventory) {
        let mut listed = self.listed.lock().unwrap();
        // Keep the last device found for each, so it's reported when it goes.
        if let Some(now) = self.link().and_then(|link| link.functions()) {
            let Functions { usb2, superspeed } = &mut listed.0;
            *usb2 = now.usb2.or(usb2.take());
            *superspeed = now.superspeed.or(superspeed.take());
        }
        let lists = |id: &Option<nusb::DeviceId>| id.as_ref().map(|id| inventory.lists(id));
        let now = [
            Some(self.present.load(Ordering::Relaxed)),
            lists(&listed.0.usb2),
            lists(&listed.0.superspeed),
        ];
        if std::mem::replace(&mut listed.1, now) != now {
            let [management, usb2, superspeed] = now.map(|it| match it {
                Some(true) => "yes",
                Some(false) => "no",
                None => "unknown",
            });
            log::info!(
                "Hub {:016X}: USB devices listed: IasisOS {management}, last known USB 2 hub \
                 {usb2}, last known SuperSpeed hub {superspeed}",
                self.work.hub
            );
        }
    }
}

pub struct Agent {
    home: Home,
    _lock: fs::File,
    sharing: crate::sharing::Sharing,
    restore_settings: Arc<crate::restore_settings::Settings>,
    confirmations: crate::confirmations::Store,
    supervision: Arc<crate::supervision::Supervision>,
    store: Result<Store, String>,
    models: Arc<Models>,
    engine: RestoreEngine,
    hubs: Mutex<BTreeMap<u64, Arc<Attendance>>>,
    /// Serialize device reservations with admission to a hub firmware update.
    updating: Mutex<FirmwareUpdates>,
    jobs: Mutex<Jobs>,
    inventory: Arc<Inventory>,
    /// Wake clients and workers when their snapshot may have changed.
    changes: Arc<Watch>,
}

const RECENT_JOBS: usize = 64;

/// The ID counter outlives even the oldest retained result.
struct Jobs {
    file: PathBuf,
    models: Arc<Models>,
    last: u64,
    entries: VecDeque<(u64, PortWork)>,
}

impl Jobs {
    fn open(file: PathBuf, models: Arc<Models>) -> Self {
        Self {
            file,
            models,
            last: 0,
            entries: VecDeque::new(),
        }
    }

    fn path(&self, id: u64) -> PathBuf {
        self.file.with_file_name("jobs").join(format!("{id}.json"))
    }

    fn recover(&mut self, changes: &Arc<Watch>) -> BTreeMap<u64, Arc<Attendance>> {
        let mut hubs = BTreeMap::new();
        let dir = self.file.with_file_name("jobs");
        let files = match fs::read_dir(&dir) {
            Ok(files) => files,
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    log::error!("Couldn't read {}: {error}", dir.display());
                }
                return hubs;
            }
        };
        for entry in files.flatten() {
            let path = entry.path();
            let Some(id) = path
                .file_stem()
                .and_then(|s| s.to_str()?.parse::<u64>().ok())
            else {
                continue;
            };
            if path != self.path(id) {
                continue;
            }
            match Run::reopen(id, &path, self.models.clone()) {
                Ok(run) => self.entries.push_back((id, run)),
                Err(error) => log::error!("Couldn't read {}: {error:#}", path.display()),
            }
        }
        self.entries
            .make_contiguous()
            .sort_unstable_by_key(|(id, _)| *id);
        for (_, run) in &self.entries {
            if run.busy() {
                run.interrupt();
                if run.ecid().is_some() {
                    let hub = hubs
                        .entry(run.hub)
                        .or_insert_with(|| Arc::new(Attendance::new(run.hub, changes.clone())));
                    hub.work.ports.lock().unwrap()[run.port.index()] =
                        job::PortSlot::new(run.clone());
                }
            }
        }
        self.prune();
        hubs
    }

    // Reserve the whole batch before launching any workers. A failed write mustn't leave a
    // running job whose ID a later agent could give to another device.
    fn allocate(&mut self, count: usize) -> Result<std::ops::RangeInclusive<u64>> {
        ensure!(count > 0, "No devices selected");
        let file = &self.file;
        let mut last = self.last;
        if last == 0 {
            last = match fs::read_to_string(file) {
                Ok(text) => text
                    .trim()
                    .parse()
                    .with_context(|| format!("Invalid job ID in {}", file.display()))?,
                Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
                Err(error) => return Err(error).with_context(|| file.display().to_string()),
            };
        }
        if let Some((id, _)) = self.entries.back() {
            last = last.max(*id);
        }
        let end = last.checked_add(count as u64).context("No job IDs left")?;
        save_last(file, end).context("Couldn't save job IDs")?;
        fs::create_dir_all(file.with_file_name("jobs"))
            .context("Couldn't create the job directory")?;
        self.last = end;
        Ok(last + 1..=end)
    }

    // Register every job before starting the first worker. A failed batch
    // must leave no devices running without an ID returned to the caller.
    fn register(&mut self, batch: impl IntoIterator<Item = (u64, PortWork)>) -> Result<()> {
        let batch: Vec<_> = batch.into_iter().collect();
        for (index, (id, run)) in batch.iter().enumerate() {
            if let Err(error) = run.assign(*id, self.path(*id), self.models.clone()) {
                let reason = format!("Couldn't save job {id}: {error:#}");
                // A rejected batch must not appear as new jobs on restart.
                // Only unlink the files this attempt successfully created.
                for (written, _) in &batch[..index] {
                    if let Err(error) = fs::remove_file(self.path(*written)) {
                        log::warn!("Couldn't remove unstarted job {written}: {error}");
                    }
                }
                bail!(reason);
            }
        }
        self.prune();
        self.entries.extend(batch);
        Ok(())
    }

    fn cancel(&self, id: u64) -> Result<()> {
        let (_, run) = self
            .entries
            .iter()
            .find(|(job, _)| *job == id)
            .with_context(|| format!("No job {id}"))?;
        run.cancel()
    }

    fn prune(&mut self) {
        if self.entries.len() <= RECENT_JOBS {
            return;
        }
        let mut completed: Vec<_> = self
            .entries
            .iter()
            .filter_map(|(id, run)| run.finished_at().map(|at| (at, *id)))
            .collect();
        if completed.len() > RECENT_JOBS {
            completed.sort_unstable();
            let keep_from = completed[completed.len() - RECENT_JOBS];
            let dir = self.file.with_file_name("jobs");
            self.entries.retain(|(id, run)| {
                let keep = run.finished_at().is_none_or(|at| (at, *id) >= keep_from);
                if !keep && let Err(error) = fs::remove_file(dir.join(format!("{id}.json"))) {
                    log::warn!("Couldn't remove job {id}: {error}");
                }
                keep
            });
        }
    }

    fn recent(&mut self) -> Vec<(u64, PortWork)> {
        self.prune();
        self.entries.iter().cloned().collect()
    }

    fn owns(&self, ecid: u64) -> bool {
        self.entries
            .iter()
            .any(|(_, run)| run.busy() && run.ecid() == Some(ecid))
    }
}

fn save_last(file: &Path, last: u64) -> Result<()> {
    let parent = file.parent().context("missing state directory")?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    writeln!(temporary, "{last}")?;
    temporary.persist(file)?;
    Ok(())
}

/// Each job with its device's name, serial and model identifier, when known.
fn job_records(
    jobs: Vec<(u64, PortWork)>,
    hubs: &[HubView],
    identity: impl Fn(u64) -> [Option<String>; 2],
) -> Vec<JobRecord> {
    jobs.into_iter()
        .map(|(id, work)| {
            let record = work.record();
            let can_cancel = record.can_cancel();
            let unsaved = record.unsaved();
            let run = record.run;
            let waiting = !run.finished()
                && hubs
                    .iter()
                    .flat_map(|hub| &hub.ports)
                    .any(|port| port.job == Some(id) && port.awaiting.is_some());
            let ecid = run.device_ecid();
            let [device, model] = ecid.map(&identity).unwrap_or_default();
            let operations = view::operations(&run, waiting, unsaved);
            JobRecord {
                id,
                can_cancel,
                kind: work.kind,
                hub: format!("{:016X}", work.hub),
                port: work.port,
                device_kind: crate::view::apple_kind(device.as_deref(), model.as_deref()),
                device,
                serial: ecid.and_then(|id| work.serial(id)),
                started_at: work.started_at,
                finished_at: record.finished_at,
                operations,
                run,
            }
        })
        .collect()
}

fn job_reply(result: Result<Vec<u64>>) -> Reply {
    match result {
        Ok(ids) => Reply::Jobs(ids),
        Err(error) => Reply::Error(crate::post_restore::message(&error)),
    }
}

/// An update disconnects every hub below it, even where they have their own PD IN.
struct UpdateScope {
    // Keep the path while the management device is in the bootloader.
    management: Option<crate::Topology>,
    downstream: Vec<u64>,
    ecids: Vec<u64>,
}

type FirmwareUpdates = BTreeMap<u64, UpdateScope>;

fn available(updating: &FirmwareUpdates, serial: u64) -> Result<()> {
    ensure!(
        !updating.contains_key(&serial),
        "The hub is updating IasisOS"
    );
    ensure!(
        !updating
            .values()
            .any(|scope| scope.downstream.contains(&serial)),
        "An upstream hub is updating IasisOS"
    );
    Ok(())
}

fn downstream_of(parent: &crate::Topology, child: &crate::Topology) -> bool {
    matches!(crate::topology::physical_port(parent, child), Ok(Some(_)))
}

fn downstream_hub(
    parent: Option<&crate::Topology>,
    snapshot: Option<&Snapshot>,
    child: &Attendance,
    enumerated: &BTreeMap<u64, crate::Topology>,
) -> bool {
    let serial = child.work.hub;
    // The session can end while its worker and the USB device both remain.
    // Management always uses USB 2, so the path covers every nested hub.
    if let Some(parent) = parent {
        if let Some(link) = child.link() {
            return downstream_of(parent, link.hub().topology());
        }
        if let Some(path) = enumerated.get(&serial) {
            return downstream_of(parent, path);
        }
    }
    snapshot.is_some_and(|usb| usb.ports.iter().any(|p| p.hub() == Some(serial)))
}

fn begin_update(
    updating: &mut FirmwareUpdates,
    serial: u64,
    management: Option<crate::Topology>,
    hub: Option<&Attendance>,
    sample: Option<(iasis_protocol::Status, Snapshot)>,
    downstream: &[Arc<Attendance>],
) -> Result<()> {
    available(updating, serial)?;
    if let Some(path) = &management {
        for other in updating
            .values()
            .filter_map(|update| update.management.as_ref())
        {
            ensure!(
                !downstream_of(path, other) && !downstream_of(other, path),
                "A connected hub on the same path is updating IasisOS"
            );
        }
    }
    let busy = |hub: &Attendance| {
        hub.work
            .ports
            .lock()
            .unwrap()
            .iter()
            .any(job::PortSlot::busy)
    };
    let operating = |status: &iasis_protocol::Status| status.ports.iter().any(|p| p.operating());
    ensure!(
        !hub.is_some_and(busy) && !sample.as_ref().is_some_and(|(s, _)| operating(s)),
        "The hub is busy with device work"
    );
    for child in downstream {
        available(updating, child.work.hub)?;
        ensure!(
            !busy(child)
                && !child
                    .link()
                    .and_then(|l| l.status())
                    .as_ref()
                    .is_some_and(operating),
            "Downstream hub {:016X} is busy with device work",
            child.work.hub
        );
    }
    let ecids = sample
        .map(|(status, snapshot)| {
            Port::ALL
                .into_iter()
                .filter_map(|port| device_ecid(&snapshot, port, status.ports[port.index()].ecid))
                .collect()
        })
        .unwrap_or_default();
    updating.insert(
        serial,
        UpdateScope {
            management,
            downstream: downstream.iter().map(|h| h.work.hub).collect(),
            ecids,
        },
    );
    Ok(())
}

fn send_signal(
    command: CommandPort,
    link: &Link,
    target: Target,
    action: PortAction,
) -> Result<()> {
    let result = link.command_for_generation(command.port, target.generation, action)?;
    if action == PortAction::PowerCycle {
        ensure!(result == CommandResult::Complete, "Power did not return");
        return Ok(());
    }
    let known = || {
        let port = link.status()?.ports[command.port.index()];
        port.ecid.filter(|_| port.generation == target.generation)
    };
    if let Some(ecid) = target.ecid.or_else(known) {
        command
            .work
            .signalled(command.port, ecid, target.generation);
    }
    // DFU clients can verify the resulting USB mode even when GoodCRC was lost.
    ensure!(
        action == PortAction::Dfu || result != CommandResult::Unconfirmed,
        "{action} delivery is unconfirmed"
    );
    Ok(())
}

/// An ECID seen on two connectors cannot identify either one as the target.
fn duplicate_ecids(ids: impl Iterator<Item = u64>) -> HashSet<u64> {
    let mut seen = HashSet::new();
    ids.filter(|id| !seen.insert(*id)).collect()
}

#[derive(Debug, Default)]
struct Identified {
    ecids: [u64; PORT_COUNT],
    skipped: Vec<String>,
}

fn button_results(results: Vec<(Port, Result<u64>)>, models: &Models) -> Result<Identified> {
    let duplicates = duplicate_ecids(
        results
            .iter()
            .filter_map(|(_, result)| result.as_ref().ok().copied()),
    );
    let several_ports = results.len() > 1;
    let mut found = Identified::default();
    for (port, result) in results {
        let reason = match result {
            Ok(id) if duplicates.contains(&id) => {
                "The same ECID appeared on multiple ports.".into()
            }
            // Some USB modes provide the ECID without repeating the chip ID.
            Ok(id) if let Some(reason) = models.restore_issue(id) => reason.into(),
            Ok(id) => {
                found.ecids[port.index()] = id;
                continue;
            }
            Err(error) if !several_ports => return Err(error),
            Err(error) => crate::post_restore::message(&error),
        };
        found
            .skipped
            .push(format!("Skipped port {}. {reason}", port.number()));
    }
    if !found.skipped.is_empty() {
        let message = found.skipped.join("\n");
        ensure!(found.ecids != [0; PORT_COUNT], "{message}");
        log::info!("{message}");
    }
    Ok(found)
}

fn device_ecid(
    snapshot: &crate::topology::Snapshot,
    port: Port,
    known: Option<u64>,
) -> Option<u64> {
    crate::identity::observe(snapshot, port).identity(known)
}

fn unavailable_device(ecid: u64, updating: &FirmwareUpdates) -> &'static str {
    if updating.values().any(|scope| scope.ecids.contains(&ecid)) {
        "The hub is updating IasisOS."
    } else {
        "The device is no longer available."
    }
}

fn submit_confirmed(
    ecids: &[u64],
    samples: impl Iterator<
        Item = (
            Arc<Attendance>,
            iasis_protocol::Status,
            crate::topology::Snapshot,
        ),
    >,
    models: &Models,
    updating: &FirmwareUpdates,
    missing: impl Fn(iasis_protocol::AppleMode) -> Option<iasis_api::Prerequisite>,
    mut start: impl FnMut(Arc<Attendance>, Target) -> Result<u64>,
) -> Result<Submission> {
    ensure!(!ecids.is_empty(), "No devices selected");
    ensure!(
        duplicate_ecids(ecids.iter().copied()).is_empty(),
        "The same ECID was confirmed twice"
    );
    let mut groups = Vec::new();
    for (hub, status, snapshot) in samples {
        let mut found = Vec::new();
        for slot in &snapshot.ports {
            for &ecid in ecids {
                if slot.has_ecid(ecid) {
                    found.push((slot.port, ecid));
                }
            }
        }
        groups.push((hub, status, snapshot, found));
    }
    let duplicates = duplicate_ecids(
        groups
            .iter()
            .flat_map(|(.., found)| found.iter().map(|&(_, id)| id)),
    );
    let mut jobs = BTreeMap::new();
    let mut skipped = BTreeMap::new();
    for (hub, status, snapshot, found) in groups {
        let mut targets = Vec::new();
        for (port, ecid) in found {
            let key = format!("{ecid:016x}");
            if duplicates.contains(&ecid) {
                skipped.insert(key, "The same ECID appeared on multiple ports.".into());
                continue;
            }
            if device_ecid(&snapshot, port, None) != Some(ecid) {
                skipped.insert(key, "The device can't be identified on this port.".into());
                continue;
            }
            if let Err(error) = hub.work.ports.lock().unwrap()[port.index()].require_idle(port) {
                skipped.insert(key, error.to_string());
                continue;
            }
            let state = &status.ports[port.index()];
            if let Err(reason) =
                crate::dfu::assess(port, &status, &snapshot).can_confirm(state, &missing)
            {
                skipped.insert(key, reason);
                continue;
            }
            #[cfg(target_os = "linux")]
            if let Err(error) = hub.verify_idle_kis(&status, &snapshot, port, ecid) {
                skipped.insert(key, error.to_string());
                continue;
            }
            targets.push(Target {
                port,
                generation: state.generation,
                ecid: Some(ecid),
            });
        }
        // Confirmed devices can move. Budget only the jobs this hub can start,
        // alongside devices already in recovery or restoring.
        let power = power::check(
            &hub,
            &status,
            &snapshot,
            models,
            Operation::Restore,
            &targets,
        );
        for target in targets {
            let key = format!("{:016x}", target.ecid.unwrap());
            if let Err(error) = &power {
                skipped.insert(key, error.to_string());
                continue;
            }
            match start(hub.clone(), target) {
                Ok(id) => {
                    jobs.insert(key, id);
                }
                Err(error) => {
                    skipped.insert(key, crate::post_restore::message(&error));
                }
            }
        }
    }
    for &ecid in ecids {
        let key = format!("{ecid:016x}");
        if !jobs.contains_key(&key) && !skipped.contains_key(&key) {
            skipped.insert(key, unavailable_device(ecid, updating).into());
        }
    }
    let submission = Submission { jobs, skipped };
    if !submission.skipped.is_empty() {
        log::info!("{}", submission.warnings());
    }
    Ok(submission)
}

fn missing_identities(
    snapshot: &crate::topology::Snapshot,
    status: &iasis_protocol::Status,
    slots: &[job::PortSlot; iasis_protocol::PORT_COUNT],
) -> u8 {
    Port::ALL
        .into_iter()
        .filter(|&port| {
            !slots[port.index()].busy()
                && !status.ports[port.index()].operating()
                && snapshot.target(port).is_some()
                && crate::identity::observe(snapshot, port)
                    .identity(None)
                    .is_none()
        })
        .fold(0, |mask, p| mask | (1 << p.index()))
}

/// A fresh USB route can precede the hub's echo of the host's restore access.
fn check_prepared(
    _hub: &Attendance,
    status: &iasis_protocol::Status,
    snapshot: &Snapshot,
    selection: &Selection,
) -> Result<()> {
    ensure!(
        status.restore_session() == Some(selection.session),
        "The hub isn't ready to restore."
    );
    check_targets(status, snapshot, &selection.targets)?;
    for target in &selection.targets {
        let port = target.port;
        let ecid = target.ecid.context("Missing device identity")?;
        ensure!(
            status.ready_mask() & (1 << port.index()) != 0,
            "Port {} isn't ready.",
            port.number()
        );
        ensure!(
            device_ecid(snapshot, port, None) == Some(ecid),
            "The device on port {} changed.",
            port.number()
        );
        crate::dfu::assess(port, status, snapshot)
            .actions(&status.ports[port.index()], crate::native::mux::missing_for)
            .restore
            .map_err(anyhow::Error::msg)?;
        #[cfg(target_os = "linux")]
        _hub.verify_idle_kis(status, snapshot, port, ecid)?;
    }
    Ok(())
}

/// Reject known conflicts before pairing or changing modes. Identification
/// can fill in missing ECIDs, so check the complete batch again afterwards.
fn check_batch(groups: &[Selection], models: &Models) -> Result<()> {
    ensure!(!groups.is_empty(), "No devices selected");
    let mut hubs = HashSet::new();
    let mut devices = HashSet::new();
    for group in groups {
        let serial = parse_serial(&group.hub).map_err(anyhow::Error::msg)?;
        ensure!(hubs.insert(serial), "The same hub is selected twice");
        for ecid in group.targets.iter().filter_map(|target| target.ecid) {
            ensure!(
                devices.insert(ecid),
                "The same ECID appeared on multiple ports."
            );
            if let Some(reason) = models.restore_issue(ecid) {
                bail!(reason);
            }
        }
    }
    Ok(())
}

/// A port can be selected once, on the attachment the client saw.
fn check_targets(
    status: &iasis_protocol::Status,
    snapshot: &Snapshot,
    selected: &[Target],
) -> Result<()> {
    ensure!(!selected.is_empty(), "no ports selected");
    for (index, target) in selected.iter().enumerate() {
        let port = target.port;
        let number = port.number();
        ensure!(
            !selected[..index].iter().any(|other| other.port == port),
            "Port {number} is selected twice"
        );
        ensure!(
            target.generation == status.ports[port.index()].generation,
            "The connection on port {number} changed. Check the device and select it again."
        );
        // An active cable can keep the generation across a swap. The firmware's
        // remembered identity and the current USB device must both agree when known.
        let live = snapshot
            .target(port)
            .and_then(|device| device.apple.as_ref())
            .and_then(|apple| apple.target_ecid());
        if let Some(expected) = target.ecid {
            ensure!(
                !snapshot.ecid_elsewhere(port, expected),
                "The device selected on port {number} appears on another port. Check your selection."
            );
            ensure!(
                [status.ports[port.index()].ecid, live]
                    .into_iter()
                    .flatten()
                    .all(|id| id == expected),
                "A different device is on port {number}. Check your selection."
            );
        }
    }
    Ok(())
}

fn preset_slot(presets: &Presets, name: &str) -> Result<usize> {
    let slot = presets
        .slot(name.trim())
        .filter(|_| !name.trim().is_empty());
    slot.with_context(|| format!("This hub has no preset named {name}"))
}

fn preset_name(name: &str) -> Result<iasis_protocol::Label> {
    let label = iasis_protocol::Label::new(name.trim()).map_err(crate::Error::InvalidSetting)?;
    ensure!(!label.as_str().is_empty(), "A preset needs a name");
    Ok(label)
}

/// A refused supply request can ask for time to renegotiate peer contracts.
/// Only repeat that explicit refusal. A transport error has an unknown outcome.
fn request_power<T>(mut send: impl FnMut() -> Result<T>) -> Result<T> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match send() {
            Err(error)
                if matches!(
                    error.downcast_ref::<crate::Error>(),
                    Some(crate::Error::Command(CommandError::ReallocatingPower))
                ) =>
            {
                if Instant::now() >= deadline {
                    return Err(crate::Error::Command(CommandError::InsufficientPower).into());
                }
                thread::sleep(Duration::from_millis(100));
            }
            result => return result,
        }
    }
}

fn check_power_cycle(
    status: &iasis_protocol::Status,
    snapshot: &crate::topology::Snapshot,
    selected: &[Target],
) -> Result<()> {
    check_targets(status, snapshot, selected)?;
    for target in selected {
        let port = target.port;
        ensure!(
            status.can_cycle(port),
            "Cannot cycle power on port {}",
            port.number()
        );
    }
    Ok(())
}

/// The caller holds the reservation lock across hubs. Check all ports before replacing any result.
fn reserve(
    jobs: &Mutex<Jobs>,
    hubs: &[(Arc<Attendance>, Vec<Target>)],
    make_run: impl Fn(&Attendance, &TargetTracker, u32) -> Result<PortWork>,
) -> Result<Vec<(Arc<Attendance>, TargetTracker, PortWork)>> {
    for (hub, targets) in hubs {
        let slots = hub.work.ports.lock().unwrap();
        for target in targets {
            slots[target.port.index()].require_idle(target.port)?;
        }
    }
    let mut reserved = Vec::new();
    for (hub, targets) in hubs {
        for target in targets {
            let tracker = TargetTracker {
                hub_serial: hub.work.hub,
                port: target.port,
                ecid: target.ecid.context("Missing device identity")?,
            };
            let run = make_run(hub, &tracker, target.generation)?;
            reserved.push((hub.clone(), tracker, run));
        }
    }
    {
        let mut jobs = jobs.lock().unwrap();
        let ids = jobs.allocate(reserved.len())?;
        jobs.register(ids.zip(reserved.iter().map(|(_, _, run)| run.clone())))?;
    }
    for (hub, tracker, work) in &reserved {
        hub.work.ports.lock().unwrap()[tracker.port.index()] = job::PortSlot::new(work.clone());
    }
    Ok(reserved)
}

fn setup_target(link: &Link, target: &Target, models: &Models) -> Result<u64> {
    let (status, snapshot) = link
        .sample()
        .context("The agent is waiting for the hub's status")?;
    let port = &status.ports[target.port.index()];
    let ecid = target.ecid.context("missing ECID")?;
    ensure!(
        link.alive() && port.generation == target.generation && port.ecid == target.ecid,
        "The connection on port {} changed. Check your selection.",
        target.port.number()
    );
    ensure!(
        view::setup_ready(
            port,
            crate::identity::observe(&snapshot, target.port),
            snapshot.target(target.port),
            models,
        ),
        "Advance Setup needs an idle, booted iPhone or iPad on port {}",
        target.port.number()
    );
    Ok(ecid)
}

fn lock_agent(state: &Path) -> Result<fs::File> {
    fs::create_dir_all(state)?;
    let lock = fs::File::create(state.join("agent.lock"))?;
    lock.try_lock()
        .with_context(|| format!("couldn't lock {} for this agent", state.display()))?;
    Ok(lock)
}

impl Agent {
    pub fn new() -> Result<Arc<Self>> {
        let home = Home::locate()?;
        let lock = lock_agent(&home.state)?;
        if let Err(error) = history::open(&home) {
            log::error!("Reports will have no history: {error:#}");
        }
        log::info!("Started {}", update::versions());
        let changes = Arc::<Watch>::default();
        let models = Arc::new(Models::open(home.state.join("device-models.json")));
        let mut jobs = Jobs::open(home.state.join("last-job"), models.clone());
        let hubs = jobs.recover(&changes);
        let supervision = Arc::new(crate::supervision::Supervision::open(&home.supervision()));
        Ok(Arc::new(Self {
            _lock: lock,
            store: Network::new()
                .and_then(|network| {
                    Store::open(
                        home.cache.join("images"),
                        &home.state,
                        network,
                        changes.clone(),
                    )
                })
                .map_err(|error| {
                    log::error!("Image store unavailable: {error:#}");
                    format!("Restore images are unavailable: {error:#}")
                }),
            models,
            engine: RestoreEngine::for_host(
                home.cache.join("restores"),
                supervision.clone(),
                changes.clone(),
            ),
            supervision,
            hubs: Mutex::new(hubs),
            updating: Mutex::default(),
            jobs: Mutex::new(jobs),
            sharing: crate::sharing::Sharing::open(
                home.state.join("usb-sharing.json"),
                changes.clone(),
            ),
            restore_settings: Arc::new(crate::restore_settings::Settings::open(
                home.state.join("restore-settings.json"),
            )),
            confirmations: crate::confirmations::Store::open(home.state.join("confirmations.json")),
            inventory: Inventory::follow(changes.clone())?,
            changes,
            home,
        }))
    }

    fn store(&self) -> Result<&Store> {
        self.store
            .as_ref()
            .map_err(|message| anyhow::Error::msg(message.clone()))
    }

    /// Each lock is released before the next subsystem is read. Request handlers hold hub ports
    /// while they take `jobs`, and the lease reporter waits on those ports.
    pub fn state(&self) -> State {
        let updating_hubs: Vec<_> = self
            .updating
            .lock()
            .unwrap()
            .keys()
            .map(|serial| format!("{serial:016X}"))
            .collect();
        let hubs: Vec<_> = self
            .hubs
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, hub)| hub.present.load(Ordering::Relaxed))
            .map(|(serial, hub)| (*serial, hub.clone()))
            .collect();
        let restore_settings = self.restore_settings.get();
        let jobs = self.jobs.lock().unwrap().recent();
        let mut hubs: Vec<_> = hubs
            .into_iter()
            .map(|(serial, hub)| {
                let link = hub.link.lock().unwrap().clone();
                let notice = hub.notice.lock().unwrap().clone();
                match link.as_ref().and_then(|link| {
                    link.hub_view(self.store.as_ref().ok(), restore_settings.setup.enroll)
                }) {
                    Some(mut view) => {
                        if updating_hubs.contains(&view.serial) {
                            for port in &mut view.ports {
                                port.switchable = false;
                                port.power_cycle = false;
                            }
                        }
                        view.notice = notice.or(view.notice);
                        view
                    }
                    None => {
                        let mut view = HubView::unreadable(
                            format!("{serial:016X}"),
                            notice.unwrap_or_else(|| "Waiting for the agent to connect.".into()),
                        );
                        if let Some(info) = *hub.outdated.lock().unwrap() {
                            view.name = info.name.as_str().to_owned();
                            view.hardware = Some(info.hardware.to_string());
                            (view.firmware, view.update) = update::offer(&info);
                            view.notice = view
                                .update
                                .is_none()
                                .then(|| "Update Iasis to use this hub.".into());
                        }
                        view
                    }
                }
            })
            .collect();
        view::entitle(&mut hubs);
        let images = match &self.store {
            Ok(store) => store.snapshot(),
            Err(error) => iasis_api::Images {
                error: Some(error.clone()),
                ..Default::default()
            },
        };
        let overall = view::overall(&hubs, &updating_hubs, &images);
        let mut state = State {
            version: env!("CARGO_PKG_VERSION").into(),
            updating_hubs,
            jobs: job_records(jobs, &hubs, |id| {
                [
                    self.models.name(id, self.store.as_ref().ok()),
                    self.models
                        .model(id)
                        .and_then(|model| model.identifier().map(str::to_owned)),
                ]
            }),
            hubs,
            images,
            sharing: self.sharing.state(),
            restore_settings,
            confirmations: self.confirmations.get(),
            supervision: self.supervision.state(),
            missing: crate::native::mux::missing().into_iter().collect(),
            overall,
        };
        iasis_api::display::fill(&mut state);
        state
    }

    pub fn release(&self) {
        for hub in self.hubs.lock().unwrap().values() {
            if let Some(link) = &*hub.link.lock().unwrap() {
                link.end();
            }
        }
    }

    fn hub(&self, serial: &str) -> Result<(Arc<Attendance>, Arc<Link>)> {
        let serial = parse_serial(serial).map_err(anyhow::Error::msg)?;
        let hub = self
            .hubs
            .lock()
            .unwrap()
            .get(&serial)
            .filter(|hub| hub.present.load(Ordering::Relaxed))
            .cloned()
            .context("The hub isn't connected")?;
        let link = hub
            .link()
            .context("The agent is not connected to this hub")?;
        Ok((hub, link))
    }

    fn reserve_command(&self, hub: &Attendance, port: Port) -> Result<CommandPort> {
        self.reserve(hub, port, CommandKind::Exclusive)
    }

    fn reserve(&self, hub: &Attendance, port: Port, kind: CommandKind) -> Result<CommandPort> {
        let updating = self.updating.lock().unwrap();
        available(&updating, hub.work.hub)?;
        hub.work.reserve(port, kind)
    }

    fn power(&self, serial: &str, port: Port, action: PortAction) -> Result<()> {
        let (hub, link) = self.hub(serial)?;
        let kind = match action {
            PortAction::Disable => CommandKind::Disable,
            _ => CommandKind::Exclusive,
        };
        let _command = self.reserve(&hub, port, kind)?;
        request_power(|| link.command(port, action))?;
        Ok(())
    }

    fn set_power_policy(&self, serial: &str, ports: &[Port], policy: PowerPolicy) -> Result<()> {
        ensure!(!ports.is_empty(), "No ports selected");
        ensure!(
            policy.valid(),
            "A limit or priority takes 5-80 W. A supply takes 4.2-20 V in 0.02 V steps and \
             0.05-4 A in 0.05 A steps"
        );
        let mut change = PolicyChange::default();
        for port in ports {
            change.0[port.index()] = Some(policy);
        }
        self.change_policies(serial, change)
    }

    /// The hub applies every policy in the change or none.
    fn change_policies(&self, serial: &str, change: PolicyChange) -> Result<()> {
        let (hub, link) = self.hub(serial)?;
        let mut commands = vec![];
        for port in Port::ALL {
            // Starting a supply cuts the port's power.
            if change.0[port.index()].is_some_and(|policy| policy.setpoint().is_some()) {
                commands.push(self.reserve(&hub, port, CommandKind::SetSupply)?);
            }
        }
        request_power(|| Ok(link.set_power_policy(change)?))?;
        link.wait_for_setting(|status| {
            let ports = status.ports.iter().zip(change.0);
            ports
                .into_iter()
                .all(|(port, policy)| policy.is_none_or(|policy| port.power_policy == policy))
        })
    }

    /// Only the ports that differ change, so a supply already running isn't restarted.
    fn apply_preset(&self, serial: &str, name: &str) -> Result<()> {
        let (_, link) = self.hub(serial)?;
        let status = link
            .status()
            .context("The hub hasn't reported its presets")?;
        let preset = status.presets.slots[preset_slot(&status.presets, name)?].unwrap();
        let mut change = PolicyChange::default();
        for (index, policy) in preset.policies.into_iter().enumerate() {
            change.0[index] = (status.ports[index].power_policy != policy).then_some(policy);
        }
        if change == PolicyChange::default() {
            return Ok(());
        }
        self.change_policies(serial, change)
    }

    fn change_presets(
        &self,
        serial: &str,
        change: impl FnOnce(&Status) -> Result<PresetChange>,
    ) -> Result<()> {
        let (_, link) = self.hub(serial)?;
        let status = link
            .status()
            .context("The hub hasn't reported its presets")?;
        let change = change(&status)?;
        let expected = status.presets.changed(change);
        let expected = expected.context("The hub can't store that preset")?;
        link.hub().preset(change)?;
        link.wait_for_setting(|status| status.presets == expected)
    }

    fn debug_usb(&self, serial: &str, port: Port, on: bool) -> Result<()> {
        let (hub, link) = self.hub(serial)?;
        let _command = self.reserve_command(&hub, port)?;
        let action = if on {
            PortAction::MapDebugUsb
        } else {
            PortAction::UnmapDebugUsb
        };
        let result = link.command(port, action)?;
        ensure!(
            result != CommandResult::Unconfirmed,
            "{action} delivery is unconfirmed"
        );
        ensure!(
            result == CommandResult::Complete,
            "the target acknowledged the request but did not confirm its Debug USB mapping"
        );
        Ok(())
    }

    /// Reserve every selected port before sending the first signal.
    fn signal(&self, selections: &[Selection], action: PortAction) -> Result<()> {
        ensure!(!selections.is_empty(), "no ports selected");
        let mut hubs = HashSet::new();
        let mut reserved = Vec::new();
        for selection in selections {
            let (hub, link, _snapshot) = if action == PortAction::PowerCycle {
                let (hub, link) = self.selected_hub(selection)?;
                let (status, snapshot) = link.observe()?;
                check_power_cycle(&status, &snapshot, &selection.targets)?;
                (hub, link, snapshot)
            } else {
                let (hub, link, _, snapshot) = self.checked(selection, |actions| match action {
                    PortAction::Dfu => actions.dfu,
                    _ => actions.restart,
                })?;
                (hub, link, snapshot)
            };
            ensure!(hubs.insert(hub.work.hub), "The same hub is selected twice");
            for &target in &selection.targets {
                let command = self.reserve_command(&hub, target.port)?;
                #[cfg(target_os = "linux")]
                if let Some(device) = _snapshot.target(target.port).filter(|d| d.is_debug_usb())
                    && let Some(ecid) = target
                        .ecid
                        .or_else(|| device_ecid(&_snapshot, target.port, None))
                {
                    let _taken = hub.work.take(target.port)?;
                    link.verify_kis(target.port, target.generation, device, ecid)?;
                }
                reserved.push((command, link.clone(), target));
            }
        }

        let failures = thread::scope(|scope| {
            let mut sends = Vec::new();
            for (command, link, target) in reserved {
                sends.push((
                    command.port,
                    scope.spawn(move || send_signal(command, &link, target, action)),
                ));
            }
            sends
                .into_iter()
                .filter_map(|(port, send)| {
                    send.join()
                        .expect("port command thread")
                        .err()
                        .map(|error| format!("Port {}: {error:#}", port.number()))
                })
                .collect::<Vec<_>>()
        });
        ensure!(failures.is_empty(), "{}", failures.join("\n"));
        Ok(())
    }

    fn advance_setup(&self, selections: &[Selection], setup: &SetupOptions) -> Result<Vec<u64>> {
        ensure!(!selections.is_empty(), "no ports selected");
        let mut named = HashSet::new();
        let mut asked = Vec::new();
        for group in selections {
            ensure!(!group.targets.is_empty(), "no ports selected");
            let serial = parse_serial(&group.hub).map_err(anyhow::Error::msg)?;
            for &target in &group.targets {
                ensure!(
                    named.insert((serial, target.port.number())),
                    "The same port is selected twice"
                );
                asked.push((serial, group, target));
            }
        }
        crate::post_restore::validate(setup)?;
        if let Some(needs) = crate::native::mux::missing() {
            bail!(needs.reason);
        }
        let updating = self.updating.lock().unwrap();
        for (serial, _, _) in &asked {
            available(&updating, *serial)?;
        }
        let mut jobs = self.jobs.lock().unwrap();
        let ids = jobs.allocate(asked.len())?;
        let mut claimed = HashSet::new();
        let batch: Vec<_> = asked
            .into_iter()
            .map(|(serial, group, target)| {
                let run = Run::setup(serial, target, setup, self.changes.clone());
                let busy = target
                    .ecid
                    .is_some_and(|id| jobs.owns(id) || !claimed.insert(id));
                (group, target, run, busy)
            })
            .collect();
        jobs.register(
            ids.clone()
                .zip(batch.iter().map(|(_, _, run, _)| run.clone())),
        )?;
        drop(jobs);
        for (group, target, run, busy) in batch {
            if busy {
                run.fail(&anyhow::anyhow!("The device is busy"));
            } else if let Err(error) = self.start_setup(group, target, &run) {
                run.fail(&error);
            }
        }
        self.changes.changed();
        Ok(ids.collect())
    }

    fn start_setup(&self, group: &Selection, target: Target, run: &PortWork) -> Result<()> {
        let (link, ecid) = {
            let (hub, link) = self.hub(&group.hub)?;
            ensure!(
                link.session() == group.session,
                "The hub reconnected. Select the devices again."
            );
            let ecid = setup_target(&link, &target, &self.models)?;
            let mut slots = hub.work.ports.lock().unwrap();
            let slot = &mut slots[target.port.index()];
            slot.require_idle(target.port)?;
            *slot = job::PortSlot::new(run.clone());
            (link, ecid)
        };
        let work = run.clone();
        let supervision = self.supervision.clone();
        let models = self.models.clone();
        thread::Builder::new()
            .name(format!("setup-{}", target.port.number()))
            .spawn(move || {
                let result = crate::post_restore::advance(
                    || setup_target(&link, &target, &models).map(Some),
                    &supervision,
                    &work,
                    |step| link.setup_step_done(target.port, ecid, step),
                );
                if let Err(error) = result {
                    work.fail(&error);
                }
            })
            .context("starting device setup")?;
        Ok(())
    }

    fn selected_hub(&self, selection: &Selection) -> Result<(Arc<Attendance>, Arc<Link>)> {
        let (hub, link) = self.hub(&selection.hub)?;
        ensure!(
            selection.session == link.session(),
            "The hub reconnected. Select the devices again."
        );
        Ok((hub, link))
    }

    /// Refuse stale selections and collect reasons for every unavailable target.
    fn checked(
        &self,
        selection: &Selection,
        takes: impl Fn(crate::dfu::Actions) -> Result<(), String>,
    ) -> Result<(Arc<Attendance>, Arc<Link>, iasis_protocol::Status, Snapshot)> {
        let (hub, link) = self.selected_hub(selection)?;
        let (status, snapshot) = link.observe()?;
        check_targets(&status, &snapshot, &selection.targets)?;
        let serial = link.hub().serial();
        let refusals: Vec<_> = selection
            .targets
            .iter()
            .filter_map(|target| {
                let port = target.port;
                let state = &status.ports[port.index()];
                let actions = crate::dfu::assess(port, &status, &snapshot)
                    .actions(state, crate::native::mux::missing_for);
                takes(actions).err().map(|reason| (port, reason))
            })
            .collect();
        if !refusals.is_empty() {
            // Name the hub as the clients do, which can take the other hubs into account.
            let key = format!("{serial:016X}");
            let title = self
                .state()
                .hubs
                .into_iter()
                .find(|view| view.serial == key)
                .map_or(key, |view| view.title);
            let refusals: Vec<_> = refusals
                .into_iter()
                .map(|(port, reason)| format!("{title} port {}: {reason}", port.number()))
                .collect();
            bail!("{}", refusals.join("\n"));
        }
        Ok((hub, link, status, snapshot))
    }

    fn diagnostics(&self, serial: &str) -> Result<Diagnostics> {
        let (_, link) = self.hub(serial)?;
        let (status, snapshot) = link.observe()?;
        Ok(view::diagnostics(status, &snapshot))
    }

    /// Read each hub's newest log entries first, so the report has them.
    fn report(&self) -> Result<String> {
        let state = self.state();
        let hubs: Vec<_> = self.hubs.lock().unwrap().values().cloned().collect();
        let hubs: Vec<_> = hubs
            .into_iter()
            .map(|hub| {
                let link = hub.link();
                if let Some(link) = &link {
                    history::follow(link.hub());
                }
                let info = link.as_ref().map(|link| *link.hub().info());
                let latest = link.and_then(|link| {
                    let (status, snapshot) = link.sample()?;
                    // Prefer the clients' view, whose title accounts for the other hubs.
                    let serial = format!("{:016X}", hub.work.hub);
                    let mut view = match state.hubs.iter().find(|view| view.serial == serial) {
                        Some(view) => view.clone(),
                        None => HubView {
                            title: serial,
                            ..link.hub_view(
                                self.store.as_ref().ok(),
                                self.restore_settings.get().setup.enroll,
                            )?
                        },
                    };
                    view::sample_power(&mut view, &status);
                    Some((view, view::diagnostics(status, &snapshot)))
                });
                HubNow {
                    serial: hub.work.hub,
                    listed: hub.present.load(Ordering::Relaxed),
                    info: info.or(*hub.outdated.lock().unwrap()),
                    latest,
                }
            })
            .collect();
        history::report::report(&state, &hubs)
    }

    fn job_host(&self, store: &Store) -> job::Host {
        job::Host {
            supervision: self.supervision.clone(),
            engine: self.engine.clone(),
            store: store.clone(),
            models: self.models.clone(),
            changes: self.changes.clone(),
        }
    }

    /// A button hold identifies ports on this hub. Pairing waits for the
    /// second hold, and a missing device needn't stop the other ports.
    fn identify_button(
        &self,
        hub: &Attendance,
        link: &Link,
        event: ButtonEvent,
    ) -> Result<Identified> {
        let host = self.job_host(self.store()?);
        let (status, snapshot) = link.observe()?;
        let selected: Vec<_> = Port::ALL
            .into_iter()
            .filter(|port| event.ports & (1 << port.index()) != 0)
            .map(|port| Target {
                port,
                generation: event.generations[port.index()],
                ecid: device_ecid(&snapshot, port, None),
            })
            .collect();
        power::check(
            hub,
            &status,
            &snapshot,
            &self.models,
            Operation::Restore,
            &selected,
        )?;

        let identify = |target: Target| -> Result<u64> {
            let port = target.port;
            check_targets(&status, &snapshot, &[target])?;
            if let Some(reason) = snapshot
                .restore_issue(port)
                .or_else(|| target.ecid.and_then(|ecid| self.models.restore_issue(ecid)))
            {
                bail!(reason);
            }
            let _reserved = {
                let updating = self.updating.lock().unwrap();
                available(&updating, hub.work.hub)?;
                hub.work.ports.lock().unwrap()[port.index()].require_idle(port)?;
                if let Some(ecid) = target.ecid {
                    ensure!(!self.jobs.lock().unwrap().owns(ecid), "The device is busy");
                    if crate::identity::confirmation_ecid(&snapshot, port) == Some(ecid)
                        && crate::dfu::assess(port, &status, &snapshot)
                            .can_confirm(
                                &status.ports[port.index()],
                                crate::native::mux::missing_for,
                            )
                            .map_err(anyhow::Error::msg)?
                    {
                        #[cfg(target_os = "linux")]
                        hub.verify_idle_kis(&status, &snapshot, port, ecid)?;
                        return Ok(ecid);
                    }
                }
                hub.work.reserve_command(port)?
            };
            let _taken = hub.work.take(port)?;
            let (tracker, _) = job::identify(&host, hub, target, || {
                ensure!(link.alive(), "The hub disconnected");
                Ok(())
            })?;
            Ok(tracker.ecid)
        };
        let results = thread::scope(|scope| {
            let tasks: Vec<_> = selected
                .into_iter()
                .map(|target| (target.port, scope.spawn(move || identify(target))))
                .collect();
            tasks
                .into_iter()
                .map(|(port, task)| {
                    let result = task.join().expect("identification worker");
                    let place = hub_port(hub.work.hub, port);
                    match &result {
                        Ok(ecid) => log::info!("{place}: identified {ecid:#X} for restore"),
                        Err(error) => {
                            log::warn!("{place}: couldn't identify the device: {error:#}")
                        }
                    }
                    (port, result)
                })
                .collect()
        });
        button_results(results, &self.models)
    }

    /// Reserve the entire selection before asking any device to pair. Only the
    /// client can submit the resulting plan, after the preparation sheet closes.
    fn plan(
        &self,
        mut groups: Vec<Selection>,
        operation: Operation,
        options: RestoreOptions,
        prep: &Preparation,
    ) -> Result<Reply> {
        // Preparation itself can move a device to recovery.
        let after = match operation {
            Operation::Restore => self.restore_settings.after_erase(&options)?,
            Operation::Revive => {
                ensure!(
                    options.is_empty(),
                    "Restore settings do not apply to Revive"
                );
                job::AfterErase::default()
            }
        };
        let store = self.store()?;
        let host = self.job_host(store);
        check_batch(&groups, &self.models)?;
        let mut reservations = Vec::new();
        let mut ports = Vec::new();
        let multiple = groups.len() > 1;
        for group in &mut groups {
            let (hub, link, status, snapshot) = self.checked(group, |a| a.restore.map(drop))?;
            power::check(
                &hub,
                &status,
                &snapshot,
                &self.models,
                operation,
                &group.targets,
            )?;
            let label = if multiple {
                let name = match status.settings.name.as_str() {
                    "" => "Iasis",
                    name => name,
                };
                format!("{name} ({}) · ", group.hub)
            } else {
                String::new()
            };
            for target in &mut group.targets {
                reservations.push(self.reserve_command(&hub, target.port)?);
                ports.push((hub.clone(), link.clone(), target, label.clone()));
            }
        }
        let failure = Mutex::new(None);
        thread::scope(|scope| {
            for (index, (hub, link, target, label)) in ports.into_iter().enumerate() {
                let host = &host;
                let failure = &failure;
                scope.spawn(move || {
                    let check = || {
                        prep.check()?;
                        ensure!(link.alive(), "The hub disconnected");
                        Ok(())
                    };
                    let result = (|| -> Result<()> {
                        check()?;
                        let _taken = hub.work.take(target.port)?;
                        let (tracker, generation) = job::identify(host, &hub, *target, check)?;
                        let ecid = tracker.ecid;
                        ensure!(!self.jobs.lock().unwrap().owns(ecid), "The device is busy");
                        if let Some(reason) = self.models.restore_issue(ecid) {
                            bail!(reason);
                        }
                        target.ecid = Some(ecid);
                        target.generation = job::prepare_recovery(
                            host,
                            &link,
                            &tracker,
                            generation,
                            check,
                            |message| prep.prompt(index, message),
                        )?;
                        Ok(())
                    })();
                    if let Err(error) = result {
                        failure.lock().unwrap().get_or_insert_with(|| {
                            prep.cancelled.store(true, Ordering::Relaxed);
                            anyhow::anyhow!(
                                "{label}Port {}: {}",
                                target.port.number(),
                                crate::post_restore::message(&error)
                            )
                        });
                    }
                });
            }
        });
        if let Some(error) = failure.into_inner().unwrap() {
            return Err(error);
        }
        // A catalog lookup can block long after the client cancels.
        drop(reservations);
        prep.check()?;
        check_batch(&groups, &self.models)?;
        let mut devices = Vec::new();
        let mut offers = BTreeMap::new();
        for group in &groups {
            for target in &group.targets {
                prep.check()?;
                let ecid = target.ecid.unwrap();
                if operation == Operation::Restore {
                    let model = self.models.model(ecid);
                    let offer = model.as_ref().and_then(|m| m.hardware()).map(|hardware| {
                        offers
                            .entry(hardware)
                            .or_insert_with(|| store.offer(hardware.0, hardware.1))
                            .clone()
                    });
                    devices.push(Planned {
                        hub: group.hub.clone(),
                        port: target.port,
                        ecid: format!("{ecid:016x}"),
                        device: model.and_then(|m| m.name(Some(store))),
                        offer,
                    });
                }
            }
        }
        // A ready device may have left while another was waiting for Trust.
        let updating = self.updating.lock().unwrap();
        for group in &groups {
            prep.check()?;
            self.prepared(group, operation, &updating)?;
        }
        Ok(match operation {
            Operation::Restore => Reply::Plan(crate::restore_settings::plan(devices, after)),
            Operation::Revive => Reply::Prepared(groups),
        })
    }

    /// Probe only idle ports, with job admission locked until the last probe.
    fn prepared(
        &self,
        group: &Selection,
        operation: Operation,
        updating: &FirmwareUpdates,
    ) -> Result<Arc<Attendance>> {
        let (hub, link) = self.hub(&group.hub)?;
        ensure!(link.session() == group.session, "The hub reconnected");
        available(updating, hub.work.hub)?;
        let (status, mut snapshot) = link.observe()?;
        for target in &group.targets {
            let port = target.port;
            hub.work.ports.lock().unwrap()[port.index()].require_idle(port)?;
            if device_ecid(&snapshot, port, None).is_none() {
                #[cfg(target_os = "linux")]
                let _taken = snapshot
                    .target(port)
                    .filter(|device| device.is_debug_usb())
                    .map(|_| hub.work.take(port))
                    .transpose()?;
                snapshot.query_port_identity(port);
            }
        }
        check_prepared(&hub, &status, &snapshot, group)?;
        power::check(
            &hub,
            &status,
            &snapshot,
            &self.models,
            operation,
            &group.targets,
        )?;
        Ok(hub)
    }

    fn revive(&self, selections: &[Selection], latest: bool) -> Result<Vec<u64>> {
        let store = self.store()?;
        check_batch(selections, &self.models)?;
        let mut checked = Vec::new();
        let updating = self.updating.lock().unwrap();
        for selection in selections {
            let hub = self.prepared(selection, Operation::Revive, &updating)?;
            checked.push((hub, selection.targets.clone()));
        }
        self.start_jobs(
            store,
            &updating,
            &checked,
            &job::Ask {
                operation: Operation::Revive,
                from_button: false,
                release: Choice::Newest { latest },
                after: job::AfterErase::default(),
            },
        )
    }

    /// Restore each confirmed device with its selected build when known.
    fn restore(
        &self,
        confirmed: &[(u64, Choice)],
        after: job::AfterErase,
        from_button: bool,
    ) -> Result<Submission> {
        let store = self.store()?;
        let hubs: Vec<_> = self.hubs.lock().unwrap().values().cloned().collect();
        // An identity probe can interrupt a native worker. Hold the reservation lock until
        // all the jobs have been admitted.
        let updating = self.updating.lock().unwrap();
        let samples = hubs.into_iter().filter_map(|hub| {
            if available(&updating, hub.work.hub).is_err() {
                return None;
            }
            let link = hub.link()?;
            let (status, mut snapshot) = link.observe().ok()?;
            let missing = missing_identities(&snapshot, &status, &hub.work.ports.lock().unwrap());
            #[cfg(target_os = "linux")]
            let missing = hub.probe_debug_usb(&mut snapshot, missing);
            if missing != 0 {
                snapshot.query_port_identities(missing);
            }
            Some((hub, status, snapshot))
        });
        let ecids: Vec<u64> = confirmed.iter().map(|(ecid, _)| *ecid).collect();
        let start = |hub, target: Target| {
            let (_, release) = confirmed
                .iter()
                .find(|(ecid, _)| Some(*ecid) == target.ecid)
                .context("The device isn't one that was confirmed")?;
            let ask = job::Ask {
                operation: Operation::Restore,
                from_button,
                release: release.clone(),
                after: after.clone(),
            };
            self.start_jobs(store, &updating, &[(hub, vec![target])], &ask)?
                .into_iter()
                .next()
                .context("No job was admitted")
        };
        submit_confirmed(
            &ecids,
            samples,
            &self.models,
            &updating,
            crate::native::mux::missing_for,
            start,
        )
    }

    fn start_jobs(
        &self,
        store: &Store,
        updating: &FirmwareUpdates,
        hubs: &[(Arc<Attendance>, Vec<Target>)],
        ask: &job::Ask,
    ) -> Result<Vec<u64>> {
        for (hub, _) in hubs {
            available(updating, hub.work.hub)?;
        }
        let reserved = reserve(&self.jobs, hubs, |hub, tracker, generation| {
            if let Some(reason) = self.models.restore_issue(tracker.ecid) {
                bail!(reason);
            }
            ensure!(
                !self.jobs.lock().unwrap().owns(tracker.ecid),
                "A selected device is busy"
            );
            let link = hub.link();
            let sample = link.as_ref().and_then(|l| l.sample());
            let mobile = self.models.supports_setup(
                Some(tracker.ecid),
                sample.as_ref().and_then(|(_, s)| s.target(tracker.port)),
            );
            Ok(Run::restore(
                tracker,
                generation,
                ask.operation,
                ask.after.setup.as_ref().filter(|_| mobile),
                self.changes.clone(),
            ))
        })?;
        let mut ids = Vec::with_capacity(reserved.len());
        for (hub, tracker, run) in reserved {
            ids.push(run.id().expect("registered before reservation"));
            *hub.notice.lock().unwrap() = None;
            job::spawn(self.job_host(store), hub, tracker, ask.clone(), run);
        }
        self.changes.changed();
        Ok(ids)
    }

    fn update(&self, serial: &str, bytes: Option<u64>, payload: &mut dyn Read) -> Result<Reply> {
        // Validate the image before reserving the hub for flashing.
        let image = match bytes {
            Some(bytes) => {
                ensure!(bytes <= UF2_BYTES, "The file is too large to be IasisOS");
                let mut uf2 = Vec::new();
                payload.take(bytes).read_to_end(&mut uf2)?;
                ensure!(
                    uf2.len() as u64 == bytes,
                    "The upload ended before the complete file arrived"
                );
                update::Image::parse(&uf2)?
            }
            None => update::Image::parse(
                update::bundled()
                    .context("This agent has no bundled IasisOS. Supply a UF2 file.")?,
            )?,
        };
        let serial = parse_serial(serial).map_err(anyhow::Error::msg)?;
        let hub = self.hubs.lock().unwrap().get(&serial).cloned();
        let link = hub
            .as_ref()
            .and_then(|hub| hub.link.lock().unwrap().clone())
            .filter(|link| link.alive());
        // A live session owns the USB claim. Otherwise check the hub directly,
        // unless it is already in the boot ROM.
        let running = match &link {
            Some(link) => Some(link.hub().clone()),
            None => crate::hubs(self.inventory.devices(), Some(serial))
                .pop()
                .map(|device| Hub::open(&device))
                .transpose()?,
        };
        if let Some(hub) = &running {
            image.check_hardware(hub.info().hardware)?;
            if bytes.is_none() && update::offer(hub.info()).1.is_none() {
                return Ok(Reply::FirmwareCurrent);
            }
        }
        let management = match &running {
            Some(hub) => Some(hub.topology().clone()),
            None => update::rom(&self.inventory.devices(), serial)
                .map(|device| crate::topology::device_path(&device)),
        };
        let enumerated = crate::hubs(self.inventory.devices(), None)
            .into_iter()
            .filter_map(|device| {
                let id = parse_serial(device.serial_number()?).ok()?;
                Some((id, crate::topology::device_path(&device)))
            })
            .collect();
        {
            let mut updating = self.updating.lock().unwrap();
            let sample = link.as_ref().and_then(|link| link.sample());
            let downstream: Vec<_> = self
                .hubs
                .lock()
                .unwrap()
                .values()
                .filter(|other| other.work.hub != serial)
                .filter(|other| {
                    downstream_hub(
                        management.as_ref(),
                        sample.as_ref().map(|(_, usb)| usb),
                        other,
                        &enumerated,
                    )
                })
                .cloned()
                .collect();
            begin_update(
                &mut updating,
                serial,
                management,
                hub.as_deref(),
                sample,
                &downstream,
            )?;
        }
        self.changes.changed();
        let result = (|| {
            if let Some(hub) = running {
                hub.enter_bootloader()
                    .context("restarting the hub in its bootloader")?;
            }
            update::write(serial, &image, &self.inventory)?;
            log::info!("Hub {serial:016X}: IasisOS written and checked");
            Ok(Reply::Ok)
        })();
        self.updating.lock().unwrap().remove(&serial);
        self.changes.changed();
        result
    }

    fn handle(&self, request: Request, payload: &mut dyn Read) -> Reply {
        let result = match request {
            Request::State | Request::Watch => {
                return Reply::State(Box::new(self.state()));
            }
            Request::Catalog => {
                return match self.store().and_then(Store::catalog) {
                    Ok(devices) => Reply::Catalog(devices),
                    Err(error) => Reply::Error(format!("{error:#}")),
                };
            }
            Request::Releases { model } => {
                return match self.store().and_then(|store| store.releases(&model)) {
                    Ok(releases) => Reply::Releases(releases),
                    Err(error) => Reply::Error(format!("{error:#}")),
                };
            }
            Request::Plan { .. } | Request::Timeline { .. } => unreachable!("streaming request"),
            Request::Restore {
                devices,
                latest,
                options,
            } => {
                let confirmed = devices
                    .into_iter()
                    .map(|device| {
                        let id = &device.ecid;
                        ensure!(
                            id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()),
                            "Invalid ECID {id}"
                        );
                        let ecid = u64::from_str_radix(id, 16)?;
                        ensure!(ecid != 0, "Invalid ECID {id}");
                        let release = match device.build {
                            Some(build) => Choice::Build(build),
                            None => Choice::Newest { latest },
                        };
                        Ok((ecid, release))
                    })
                    .collect::<Result<Vec<_>>>();
                let after = self.restore_settings.after_erase(&options);
                return match confirmed.and_then(|confirmed| self.restore(&confirmed, after?, false))
                {
                    Ok(submission) => Reply::Submission(submission),
                    Err(error) => Reply::Error(crate::post_restore::message(&error)),
                };
            }
            Request::Revive { hubs, latest } => return job_reply(self.revive(&hubs, latest)),
            Request::Dfu { hubs } => self.signal(&hubs, PortAction::Dfu),
            Request::Restart { hubs } => self.signal(&hubs, PortAction::Restart),
            Request::AdvanceSetup { hubs, setup } => {
                return job_reply(
                    self.restore_settings
                        .setup(&setup)
                        .and_then(|setup| self.advance_setup(&hubs, &setup)),
                );
            }
            Request::Power {
                hub,
                port,
                on,
                supply,
            } => self.power(
                &hub,
                port,
                if on {
                    PortAction::Enable(supply)
                } else {
                    PortAction::Disable
                },
            ),
            Request::PowerCycle { hubs } => self.signal(&hubs, PortAction::PowerCycle),
            Request::SetPowerPolicy { hub, ports, policy } => {
                self.set_power_policy(&hub, &ports, policy)
            }
            Request::SetPortLabel { hub, port, label } => self.hub(&hub).and_then(|(_, link)| {
                let label = label.trim();
                link.hub().set_port_label(port, label)?;
                link.wait_for_setting(|status| {
                    status.settings.port_labels[port.index()].as_str() == label
                })
            }),
            Request::SavePreset { hub, name } => self.change_presets(&hub, |status| {
                let name = preset_name(&name)?;
                let presets = &status.presets;
                let free = || presets.slots.iter().position(Option::is_none);
                let slot = presets.slot(name.as_str()).or_else(free).with_context(|| {
                    format!(
                        "This hub holds {} presets. Remove one first.",
                        presets.slots.len()
                    )
                })?;
                let policies = status.ports.map(|port| port.power_policy);
                Ok(PresetChange::Save(slot as u8, Preset { name, policies }))
            }),
            Request::RenamePreset { hub, name, to } => self.change_presets(&hub, |status| {
                let slot = preset_slot(&status.presets, &name)?;
                let to = preset_name(&to)?;
                ensure!(
                    status
                        .presets
                        .slot(to.as_str())
                        .is_none_or(|other| other == slot),
                    "This hub already has a preset named {}",
                    to.as_str()
                );
                let policies = status.presets.slots[slot].map(|preset| preset.policies);
                let policies = policies.context("The preset was removed")?;
                Ok(PresetChange::Save(
                    slot as u8,
                    Preset { name: to, policies },
                ))
            }),
            Request::ApplyPreset { hub, name } => self.apply_preset(&hub, &name),
            Request::RemovePreset { hub, name } => self.change_presets(&hub, |status| {
                Ok(PresetChange::Remove(
                    preset_slot(&status.presets, &name)? as u8
                ))
            }),
            Request::SetBootPreset { hub, name } => self.change_presets(&hub, |status| {
                let presets = &status.presets;
                let slot = name.map(|name| preset_slot(presets, &name)).transpose()?;
                Ok(PresetChange::Boot(slot.map(|slot| slot as u8)))
            }),
            Request::DebugUsb { hub, port, on } => self.debug_usb(&hub, port, on),
            Request::Brightness { hub, percent } => self.hub(&hub).and_then(|(_, link)| {
                link.hub().brightness(percent)?;
                link.wait_for_setting(|status| status.settings.brightness == percent)
            }),
            Request::Rename { hub, name } => self.hub(&hub).and_then(|(_, link)| {
                let name = name.trim();
                link.hub().rename(name)?;
                link.wait_for_setting(|status| status.settings.name.as_str() == name)
            }),
            Request::Update { hub, bytes } => {
                return self.update(&hub, bytes, payload).unwrap_or_else(|error| {
                    log::error!("Hub {hub}: IasisOS update failed: {error:#}");
                    Reply::Error(format!("{error:#}"))
                });
            }
            Request::Download { model, build } => self
                .store()
                .and_then(|store| store.download(&model, build.as_deref())),
            Request::Import { name, bytes } => self
                .store()
                .and_then(|store| store.import(&name, payload, bytes))
                .map(|image| {
                    let (version, build) = (image.product_version, image.build_version);
                    log::info!("Imported {version} ({build})");
                })
                .inspect_err(|error| log::warn!("Image import failed: {error:#}")),
            Request::Report => {
                return match self.report() {
                    Ok(report) => Reply::Report(report),
                    Err(error) => Reply::Error(format!("{error:#}")),
                };
            }
            Request::CancelJob { id } => self.jobs.lock().unwrap().cancel(id),
            Request::CancelDownload { image } => {
                self.store().and_then(|store| store.cancel_download(&image))
            }
            Request::RetryDownload { image } => {
                self.store().and_then(|store| store.retry_download(&image))
            }
            Request::Remove { image } => self.store().and_then(|store| store.remove(&image)),
            Request::Sharing { enabled } => self.sharing.configure(enabled),
            Request::RestoreSettings(options) => self.restore_settings.change(&options),
            Request::SetConfirmation { hazard, ask } => self.confirmations.set(hazard, ask),
            Request::CreateSupervision => self.supervision.create().inspect_err(|error| {
                log::warn!("Supervision identity creation failed: {error:#}");
            }),
            Request::CheckSupervisionAccess => return Reply::Ok,
            Request::ImportSupervision { pkcs12, password } => {
                let password = SecretString::from(password);
                base64::engine::general_purpose::STANDARD
                    .decode(pkcs12)
                    .context("the archive is not base64")
                    .and_then(|archive| self.supervision.import(&archive, &password))
                    .inspect_err(|error| {
                        log::warn!("Supervision identity import failed: {error:#}");
                    })
            }
            Request::Diagnostics { hub } => {
                return match self.diagnostics(&hub) {
                    Ok(diagnostics) => Reply::Diagnostics(Box::new(diagnostics)),
                    Err(error) => Reply::Error(format!("{error:#}")),
                };
            }
            Request::ExportSupervision { password } => {
                let password = SecretString::from(password);
                return match self.supervision.export(&password) {
                    Ok(archive) => Reply::Supervision(
                        base64::engine::general_purpose::STANDARD.encode(archive),
                    ),
                    Err(error) => Reply::Error(format!("{error:#}")),
                };
            }
        };
        self.changes.changed();
        match result {
            Ok(()) => Reply::Ok,
            Err(error) => Reply::Error(format!("{error:#}")),
        }
    }

    /// Serve button requests for the lifetime of this hub session. A Restore hold uses the
    /// restore settings like any request without overrides.
    fn attend(&self, device: &DeviceInfo, hub: &Arc<Attendance>) -> Result<()> {
        let opened = Hub::open(device).context(
            "Couldn't open the hub's management interface. Check for another running agent.",
        )?;
        // A hub with another protocol version still has a log, which each retry reads.
        history::follow(&opened);
        let info = *opened.info();
        let link = Arc::new(Link::open(
            opened,
            hub.work.clone(),
            self.models.clone(),
            self.inventory.clone(),
            self.restore_settings.clone(),
        )?);
        log::info!(
            "Hub {:016X}: connected, IasisOS {}",
            link.hub().serial(),
            update::describe(info.firmware, &info.build)
        );
        *hub.link.lock().unwrap() = Some(link.clone());
        *hub.notice.lock().unwrap() = None;
        *hub.outdated.lock().unwrap() = None;
        self.changes.changed();
        let result = (|| -> Result<()> {
            link.restore_ready(self.store.is_ok())?;
            let mut seen = link.changes().count();
            let mut last_request = None;
            let mut last_confirmed = None;
            let mut skipped = Vec::new();
            loop {
                ensure!(link.alive(), link.failure());
                let status = link.status().context("Waiting for the hub's status")?;
                if let Some(selection) = status.confirmed_restore
                    && selection.session == link.session()
                    && Some(selection.request) != last_confirmed
                {
                    last_confirmed = Some(selection.request);
                    let result = self
                        .restore_settings
                        .after_erase(&RestoreOptions::default())
                        .and_then(|after| {
                            let confirmed: Vec<_> = selection
                                .ecids
                                .iter()
                                .filter(|&&ecid| ecid != 0)
                                .map(|ecid| (*ecid, HOLD_RELEASE))
                                .collect();
                            self.restore(&confirmed, after, true)
                        });
                    let mut notices = if last_request == Some(selection.request) {
                        std::mem::take(&mut skipped)
                    } else {
                        Vec::new()
                    };
                    match result {
                        Ok(submission) if !submission.skipped.is_empty() => {
                            notices.push(submission.warnings());
                        }
                        Err(error) => notices.push(format!("{error:#}")),
                        _ => {}
                    }
                    if !notices.is_empty() {
                        *hub.notice.lock().unwrap() = Some(notices.join("\n"));
                    }
                    self.changes.changed();
                }
                if let Some(event) = status.button
                    && event.session == Some(link.session())
                    && event.gesture == iasis_protocol::Gesture::Restore
                    && Some(event.id) != last_request
                {
                    last_request = Some(event.id);
                    skipped.clear();
                    let mut identified = RestoreSelection {
                        session: link.session(),
                        request: event.id,
                        ecids: [0; PORT_COUNT],
                    };
                    match self.identify_button(hub, &link, event) {
                        Ok(found) => {
                            skipped = found.skipped;
                            *hub.notice.lock().unwrap() =
                                (!skipped.is_empty()).then(|| skipped.join("\n"));
                            identified.ecids = found.ecids;
                        }
                        Err(error) => *hub.notice.lock().unwrap() = Some(format!("{error:#}")),
                    }
                    self.changes.changed();
                    if let Err(error) = link.identified(identified)
                        && link.hub().status()?.button == Some(event)
                    {
                        return Err(error);
                    }
                }
                seen = link.changes().wait(seen, None);
            }
        })();
        *hub.link.lock().unwrap() = None;
        self.changes.changed();
        result
    }

    /// Map Debug USB once per eligible attachment. A sleeping Neo and a locked M3 can both
    /// show only Debug USB. The Neo needs the mapping to identify itself when it wakes.
    fn present(&self) {
        loop {
            let seen = self.changes.count();
            let hubs: Vec<(u64, Arc<Attendance>)> = self
                .hubs
                .lock()
                .unwrap()
                .iter()
                .map(|(serial, hub)| (*serial, hub.clone()))
                .collect();
            for (serial, hub) in hubs {
                let Some(link) = hub.link.lock().unwrap().clone() else {
                    continue;
                };
                if !hub.present.load(Ordering::Relaxed) || !link.alive() {
                    continue;
                }
                for (port, generation) in link.unpresented() {
                    let Ok(command) = self.reserve_command(&hub, port) else {
                        continue;
                    };
                    if !link.begin_presentation(&command, generation) {
                        continue;
                    }
                    log::info!(
                        "{}: mapping Debug USB because the target isn't on USB",
                        hub_port(serial, port)
                    );
                    // The command logs its own result.
                    let _ = link.command_for_generation(port, generation, PortAction::MapDebugUsb);
                }
            }
            self.changes.wait(seen, None);
        }
    }

    /// A newly available host service can enable actions on an existing attachment.
    #[cfg(windows)]
    fn follow_prerequisites(&self) {
        let mut available = None;
        loop {
            let now = crate::native::mux::apple_devices();
            let before = available.replace(now);
            if before != Some(now) {
                log::info!(
                    "Apple's usbmuxd {}",
                    if now { "found" } else { "not found" }
                );
            }
            if before.is_some_and(|was| was != now) {
                let links: Vec<Arc<Link>> = self
                    .hubs
                    .lock()
                    .unwrap()
                    .values()
                    .filter_map(|hub| hub.link.lock().unwrap().clone())
                    .collect();
                for link in links {
                    link.reassess();
                }
                self.changes.changed();
            }
            thread::sleep(PREREQUISITES);
        }
    }

    /// Watch USB arrivals and departures for as long as the agent socket is available.
    pub fn run(self: &Arc<Self>, options: &Options) -> Result<()> {
        socket::serve(self.clone())?;
        #[cfg(unix)]
        {
            let agent = self.clone();
            thread::Builder::new()
                .name("usb-sharing".into())
                .spawn(move || {
                    agent.sharing.run(|| {
                        agent
                            .hubs
                            .lock()
                            .unwrap()
                            .iter()
                            .filter_map(|(serial, hub)| {
                                let link = hub.link.lock().unwrap().clone()?;
                                (hub.present.load(Ordering::Relaxed) && link.alive())
                                    .then_some((*serial, link))
                            })
                            .collect()
                    })
                })?;
        }
        {
            let agent = self.clone();
            thread::Builder::new()
                .name("debug-usb".into())
                .spawn(move || agent.present())?;
        }
        #[cfg(windows)]
        {
            let agent = self.clone();
            thread::Builder::new()
                .name("prerequisites".into())
                .spawn(move || agent.follow_prerequisites())?;
        }
        let mut attendants: BTreeMap<u64, Attendant> = BTreeMap::new();
        let mut errors: BTreeMap<u64, String> = BTreeMap::new();
        let mut ended: BTreeMap<u64, (nusb::DeviceId, Instant)> = BTreeMap::new();
        loop {
            let seen = self.changes.count();
            let mut wake: Option<Instant> = None;
            let finished: Vec<u64> = attendants
                .iter()
                .filter(|(_, attendant)| attendant.done.load(Ordering::Acquire))
                .map(|(serial, _)| *serial)
                .collect();
            for serial in finished {
                let Attendant {
                    thread,
                    started,
                    device,
                    ..
                } = attendants.remove(&serial).unwrap();
                ended.insert(serial, (device, Instant::now()));
                let (message, outdated) = match thread.join() {
                    Ok(Ok(())) => (String::new(), None),
                    Ok(Err(error)) => (
                        format!("{error:#}"),
                        match error.downcast_ref() {
                            Some(&crate::Error::Firmware(info)) => Some(info),
                            _ => None,
                        },
                    ),
                    Err(_) => ("Hub monitor thread panicked".into(), None),
                };
                if errors.get(&serial) != Some(&message)
                    || started.elapsed() > Duration::from_secs(5)
                {
                    log::warn!("Hub {serial:016X}: connection failed or ended: {message}");
                }
                if let Some(hub) = self.hubs.lock().unwrap().get(&serial) {
                    *hub.notice.lock().unwrap() = Some(message.clone());
                    *hub.outdated.lock().unwrap() = outdated;
                }
                errors.insert(serial, message);
                self.changes.changed();
            }
            let mut hubs = self.hubs.lock().unwrap();
            let mut listed = HashSet::new();
            let mut changed = false;
            for device in crate::hubs(self.inventory.devices(), options.serial) {
                let Some(serial) = device.serial_number().and_then(|s| parse_serial(s).ok()) else {
                    continue;
                };
                let hub = hubs
                    .entry(serial)
                    .or_insert_with(|| Arc::new(Attendance::new(serial, self.changes.clone())))
                    .clone();
                listed.insert(serial);
                changed |= hub.set_present(true);
                if attendants.contains_key(&serial) {
                    continue;
                }
                // New enumerations bypass the retry delay for an existing hub.
                if let Some((id, at)) = ended.get(&serial)
                    && *id == device.id()
                    && at.elapsed() < RETRY
                {
                    let retry = *at + RETRY;
                    wake = Some(wake.map_or(retry, |wake| wake.min(retry)));
                    continue;
                }
                let agent = self.clone();
                let id = device.id();
                let done = Arc::new(AtomicBool::new(false));
                let thread = thread::spawn({
                    let done = done.clone();
                    move || {
                        let result = agent.attend(&device, &hub);
                        done.store(true, Ordering::Release);
                        agent.changes.changed();
                        result
                    }
                });
                attendants.insert(
                    serial,
                    Attendant {
                        thread,
                        started: Instant::now(),
                        device: id,
                        done,
                    },
                );
            }
            for (serial, hub) in hubs.iter() {
                if !listed.contains(serial) {
                    changed |= hub.set_present(false);
                }
                hub.log_usb(&self.inventory);
            }
            drop(hubs);
            if changed {
                self.changes.changed();
            }
            self.changes.wait(seen, wake);
        }
    }
}

struct Attendant {
    thread: JoinHandle<Result<()>>,
    started: Instant,
    device: nusb::DeviceId,
    /// Publish completion before waking the thread that joins this attendant.
    done: Arc<AtomicBool>,
}

/// Authorise Linux clients using the kernel's peer credentials and local polkit policy.
#[cfg(target_os = "linux")]
mod access {
    use std::{
        fs, io,
        os::{fd::AsRawFd, unix::net::UnixStream},
        process::{Command, Stdio},
    };

    use nix::{
        libc,
        sys::socket::{getsockopt, sockopt},
        unistd::{getegid, geteuid},
    };

    const CONTROL: &str = "tools.iasis.control";
    const SUPERVISION: &str = "tools.iasis.supervision";

    /// A connected client, as polkit identifies it.
    pub(super) struct Peer {
        pid: i32,
        uid: u32,
        /// Pairs with the PID to distinguish a reused process ID.
        start: Option<u64>,
    }

    pub(super) fn admit(stream: &UnixStream) -> Result<Peer, String> {
        let credentials = getsockopt(stream, sockopt::PeerCredentials)
            .map_err(|error| format!("reading the client's credentials: {error}"))?;
        let groups =
            groups(stream).map_err(|error| format!("reading the client's groups: {error}"))?;
        let peer = Peer {
            pid: credentials.pid(),
            uid: credentials.uid(),
            start: start_time(credentials.pid()),
        };
        let agent = (geteuid().as_raw(), getegid().as_raw());
        if member(peer.uid, &groups, agent) || peer.allowed(CONTROL, false) {
            Ok(peer)
        } else {
            Err("Iasis serves the person signed in at this computer and the iasis group".into())
        }
    }

    impl Peer {
        /// Exporting or replacing the supervision identity needs an administrator's approval,
        /// whoever may restore devices. polkit asks for it in the client's session.
        pub(super) fn approve_supervision(&self) -> Result<(), String> {
            if self.uid == 0 || self.uid == geteuid().as_raw() || self.allowed(SUPERVISION, true) {
                Ok(())
            } else {
                Err(
                    "Exporting or replacing the supervision identity needs an administrator's \
                     approval. Where no approval prompt appears, as over SSH, run iasis with sudo."
                        .into(),
                )
            }
        }

        fn allowed(&self, action: &str, ask: bool) -> bool {
            let Some(start) = self.start else {
                return false;
            };
            Command::new("pkcheck")
                .args(["--action-id", action, "--process"])
                .arg(format!("{},{start},{}", self.pid, self.uid))
                .args(ask.then_some("--allow-user-interaction"))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        }
    }

    fn member(uid: u32, groups: &[u32], (agent_uid, agent_gid): (u32, u32)) -> bool {
        uid == 0 || uid == agent_uid || groups.contains(&agent_gid)
    }

    fn groups(stream: &UnixStream) -> io::Result<Vec<u32>> {
        let mut groups: Vec<libc::gid_t> = vec![0; 64];
        loop {
            let mut length = (groups.len() * size_of::<libc::gid_t>()) as libc::socklen_t;
            // SAFETY: the buffer holds `length` bytes, and the kernel writes
            // at most that many.
            let result = unsafe {
                libc::getsockopt(
                    stream.as_raw_fd(),
                    libc::SOL_SOCKET,
                    libc::SO_PEERGROUPS,
                    groups.as_mut_ptr().cast(),
                    &mut length,
                )
            };
            let count = length as usize / size_of::<libc::gid_t>();
            if result == 0 {
                groups.truncate(count);
                return Ok(groups);
            }
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ERANGE) || count <= groups.len() {
                return Err(error);
            }
            groups.resize(count, 0);
        }
    }

    fn start_time(pid: i32) -> Option<u64> {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        parse_start_time(&stat)
    }

    /// Field 22 of `/proc/<pid>/stat`. Field 2, the command name, is in
    /// parentheses and may hold spaces and parentheses itself.
    fn parse_start_time(stat: &str) -> Option<u64> {
        stat.rsplit_once(')')?
            .1
            .split_whitespace()
            .nth(19)?
            .parse()
            .ok()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn root_the_agents_user_and_its_group_are_members() {
            let agent = (971, 971);
            assert!(member(0, &[], agent));
            assert!(member(971, &[], agent));
            assert!(member(1000, &[1000, 971], agent));
            assert!(!member(1000, &[1000, 27], agent));
        }

        #[test]
        fn a_start_time_survives_a_command_name_with_parentheses() {
            let stat = "4242 (a) (b c) S 1 4242 4242 0 -1 4194560 120 0 0 0 1 0 0 0 20 0 1 0                         987654 12345 67 18446744073709551615";
            assert_eq!(parse_start_time(stat), Some(987654));
        }
    }
}

/// A single instruction for the sheet, even when several devices prompt together.
struct Preparation<'a> {
    cancelled: &'a AtomicBool,
    prompts: Mutex<BTreeMap<usize, iasis_api::PairingPrompt>>,
    report: &'a (dyn Fn(&str) + Sync),
}

impl Preparation<'_> {
    fn check(&self) -> Result<()> {
        ensure!(
            !self.cancelled.load(Ordering::Relaxed),
            "Preparation cancelled"
        );
        Ok(())
    }

    fn prompt(&self, index: usize, message: Option<iasis_api::PairingPrompt>) {
        use iasis_api::PairingPrompt::{Trust, Unlock};
        let mut prompts = self.prompts.lock().unwrap();
        let instruction = |waiting: &BTreeMap<usize, iasis_api::PairingPrompt>| match (
            waiting.values().any(|p| *p == Trust),
            waiting.values().any(|p| *p == Unlock),
        ) {
            (true, true) => "Unlock and tap Trust, or manually enter recovery mode.",
            (true, false) => Trust.recovery_instruction(),
            (false, true) => Unlock.recovery_instruction(),
            (false, false) => "",
        };
        let current = instruction(&prompts);
        if let Some(message) = message {
            prompts.insert(index, message);
        } else {
            prompts.remove(&index);
        }
        let next = instruction(&prompts);
        if next != current {
            (self.report)(next);
        }
    }
}

mod socket {
    use super::*;
    use crate::timeline::Cursor;
    use std::{
        fs,
        io::{BufRead, BufReader, Read, Write},
        net::Shutdown,
        path::PathBuf,
    };

    #[cfg(unix)]
    use std::os::unix::net::{UnixListener, UnixStream};
    #[cfg(windows)]
    use uds_windows::{UnixListener, UnixStream};

    #[derive(Clone, Copy)]
    enum Clients {
        /// Everyone the agent serves.
        All,
        /// Elevated administrators. On Windows, only they may export or replace the
        /// supervision identity.
        #[cfg(windows)]
        Administrators,
    }

    /// On Linux, authorise the peer after accepting the connection. macOS and Windows
    /// restrict the socket itself.
    pub fn serve(agent: Arc<Agent>) -> Result<()> {
        if let Some(parent) = agent.home.socket().parent() {
            fs::create_dir_all(parent)?;
        }
        listen(&agent, agent.home.socket(), Clients::All)?;
        #[cfg(windows)]
        listen(
            &agent,
            agent.home.administrators_socket(),
            Clients::Administrators,
        )?;
        Ok(())
    }

    fn listen(agent: &Arc<Agent>, path: PathBuf, clients: Clients) -> Result<()> {
        fs::remove_file(&path).ok();
        let listener = UnixListener::bind(&path)
            .with_context(|| format!("listening on {}", path.display()))?;
        match clients {
            Clients::All => crate::permissions::open_to_clients(&path)?,
            #[cfg(windows)]
            Clients::Administrators => crate::permissions::open_to_administrators(&path)?,
        }
        let agent = agent.clone();
        thread::Builder::new()
            .name("socket".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let agent = agent.clone();
                    thread::spawn(move || {
                        #[cfg(target_os = "linux")]
                        let peer = match access::admit(&stream) {
                            Ok(peer) => peer,
                            Err(refusal) => {
                                let mut stream = stream;
                                let _ = send(&mut stream, &Reply::Error(refusal));
                                return;
                            }
                        };
                        // Restoring devices doesn't let a client export or replace the
                        // supervision identity.
                        let handle = |request: Request, payload: &mut dyn Read| {
                            if matches!(
                                request,
                                Request::CheckSupervisionAccess
                                    | Request::ImportSupervision { .. }
                                    | Request::ExportSupervision { .. }
                            ) {
                                #[cfg(target_os = "linux")]
                                let approval = peer.approve_supervision();
                                #[cfg(windows)]
                                let approval = clients.approve_supervision();
                                // The identity belongs to the signed-in user the agent runs as,
                                // and only they can reach its socket.
                                #[cfg(target_os = "macos")]
                                let approval: Result<(), String> = Ok(());
                                if let Err(refusal) = approval {
                                    return Reply::Error(refusal);
                                }
                            }
                            agent.handle(request, payload)
                        };
                        let _ = converse(
                            stream,
                            &agent.changes,
                            handle,
                            |hubs, operation, options, prep| {
                                agent.plan(hubs, operation, options, prep)
                            },
                            || agent.state(),
                            |hub, cursor| cursor.poll(&agent.hub(hub)?.1),
                        );
                    });
                }
            })?;
        Ok(())
    }

    #[cfg(windows)]
    impl Clients {
        fn approve_supervision(self) -> Result<(), String> {
            match self {
                Self::Administrators => Ok(()),
                Self::All => Err("Exporting or replacing the supervision identity needs an \
                                  administrator. Run iasis supervision in a terminal opened as \
                                  administrator."
                    .into()),
            }
        }
    }

    fn send(stream: &mut UnixStream, reply: &Reply) -> Result<()> {
        let mut line = serde_json::to_vec(reply)?;
        line.push(b'\n');
        stream.write_all(&line)?;
        Ok(())
    }

    fn converse(
        mut stream: UnixStream,
        changes: &Watch,
        mut handle: impl FnMut(Request, &mut dyn Read) -> Reply,
        plan: impl FnOnce(Vec<Selection>, Operation, RestoreOptions, &Preparation) -> Result<Reply>
        + Send,
        state: impl Fn() -> State + Sync,
        read: impl Fn(&str, &mut Cursor) -> Result<Option<iasis_api::Timeline>> + Sync,
    ) -> Result<()> {
        let mut reader = BufReader::new(stream.try_clone()?);
        // A request line can carry a password.
        let mut line = Zeroizing::new(String::new());
        let subscription = loop {
            line.zeroize();
            if reader.read_line(&mut line)? == 0 {
                return Ok(());
            }
            match serde_json::from_str::<Request>(&line) {
                Ok(
                    request @ (Request::Watch | Request::Plan { .. } | Request::Timeline { .. }),
                ) => break request,
                Ok(request) => {
                    let mut payload = (&mut reader).take(request.payload());
                    let reply = handle(request, &mut payload);
                    send(&mut stream, &reply)?;
                    // An unread payload has no delimiter separating it from the next request.
                    if payload.limit() > 0 {
                        return Ok(());
                    }
                }
                Err(error) => send(
                    &mut stream,
                    &Reply::Error(format!("unreadable request: {error}")),
                )?,
            }
        };
        // EOF cancels the request even if there is nothing new to write.
        let notify = !matches!(subscription, Request::Timeline { .. });
        let gone = AtomicBool::new(false);
        thread::scope(|scope| {
            let writer = scope.spawn(|| {
                let result = match subscription {
                    Request::Watch => watch(&mut stream, changes, &gone, &state),
                    Request::Timeline { hub, port, samples } => {
                        timeline(&mut stream, changes, &gone, port, samples, |cursor| {
                            read(&hub, cursor)
                        })
                    }
                    Request::Plan {
                        hubs,
                        operation,
                        options,
                    } => {
                        let socket = Mutex::new(&mut stream);
                        let prep = Preparation {
                            cancelled: &gone,
                            prompts: Mutex::default(),
                            report: &|message| {
                                if send(
                                    &mut socket.lock().unwrap(),
                                    &Reply::Preparing(message.into()),
                                )
                                .is_err()
                                {
                                    gone.store(true, Ordering::Relaxed);
                                }
                            },
                        };
                        let reply = plan(hubs, operation, options, &prep)
                            .unwrap_or_else(|e| Reply::Error(crate::post_restore::message(&e)));
                        send(socket.into_inner().unwrap(), &reply)
                    }
                    _ => unreachable!(),
                };
                let _ = stream.shutdown(Shutdown::Both);
                result
            });
            let mut rest = [0; 256];
            while matches!(reader.get_mut().read(&mut rest), Ok(1..)) {}
            gone.store(true, Ordering::Relaxed);
            if notify {
                changes.changed();
            }
            writer.join().unwrap_or(Ok(()))
        })
    }

    fn timeline(
        stream: &mut UnixStream,
        changes: &Watch,
        gone: &AtomicBool,
        port: Port,
        samples: bool,
        read: impl Fn(&mut Cursor) -> Result<Option<iasis_api::Timeline>>,
    ) -> Result<()> {
        let mut cursor = Cursor::new(port, samples);
        let mut seen = changes.count();
        while !gone.load(Ordering::Relaxed) {
            match read(&mut cursor) {
                Ok(Some(update)) => send(stream, &Reply::Timeline(update))?,
                Ok(None) => {}
                Err(error) => return send(stream, &Reply::Error(format!("{error:#}"))),
            }
            if samples {
                thread::sleep(cursor.next.saturating_duration_since(Instant::now()));
            } else {
                seen = changes.wait(seen, Some(cursor.next));
            }
        }
        Ok(())
    }

    /// Stream changes until the client disconnects.
    fn watch(
        stream: &mut UnixStream,
        changes: &Watch,
        gone: &AtomicBool,
        mut snapshot: impl FnMut() -> State,
    ) -> Result<()> {
        let mut last = Vec::new();
        let mut seen = changes.count();
        while !gone.load(Ordering::Relaxed) {
            let frame = serde_json::to_vec(&Reply::State(Box::new(snapshot())))?;
            if frame != last {
                stream.write_all(&frame)?;
                stream.write_all(b"\n")?;
                last = frame;
            }
            seen = changes.wait(seen, None);
        }
        Ok(())
    }

    pub struct Client {
        reader: BufReader<UnixStream>,
    }

    impl Client {
        /// Connect to the local service and report platform-specific startup instructions on
        /// failure.
        pub fn connect(home: &Home) -> Result<Self> {
            // Only an elevated administrator gets through, and may then also export or
            // replace the supervision identity.
            #[cfg(windows)]
            if let Ok(stream) = UnixStream::connect(home.administrators_socket()) {
                return Ok(Self {
                    reader: BufReader::new(stream),
                });
            }
            let path = home.socket();
            match UnixStream::connect(&path) {
                Ok(stream) => Ok(Self {
                    reader: BufReader::new(stream),
                }),
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                    ) =>
                {
                    let start = if std::env::var_os("IASIS_HOME").is_some() {
                        "Run iasisd with the same IASIS_HOME."
                    } else if cfg!(target_os = "macos") {
                        "Open the Iasis app and allow its background activity in Login Items."
                    } else if cfg!(target_os = "linux") {
                        "Run `sudo systemctl start iasisd` to start the service."
                    } else {
                        "Run `sc.exe start iasisd` as an administrator to start the service."
                    };
                    bail!("No agent is listening at {}. {start}", path.display())
                }
                Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                    if cfg!(windows) {
                        bail!(
                            "Iasis serves Administrators and the person signed in at this computer"
                        )
                    }
                    bail!("the agent belongs to another user")
                }
                Err(error) => Err(error).with_context(|| path.display().to_string()),
            }
        }

        pub fn ask(&mut self, request: &Request) -> Result<Reply> {
            let mut line = Zeroizing::new(serde_json::to_vec(request)?);
            line.push(b'\n');
            self.reader.get_mut().write_all(&line)?;
            self.receive()
        }

        pub fn receive_by(&mut self, deadline: Instant) -> Result<Option<Reply>> {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            self.reader.get_ref().set_read_timeout(Some(left))?;
            let reply = self.receive();
            self.reader.get_ref().set_read_timeout(None)?;
            match reply {
                Err(error)
                    if error.downcast_ref::<std::io::Error>().is_some_and(|error| {
                        matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        )
                    }) =>
                {
                    Ok(None)
                }
                reply => reply.map(Some),
            }
        }

        pub fn receive(&mut self) -> Result<Reply> {
            let mut line = Vec::new();
            self.reader.read_until(b'\n', &mut line)?;
            ensure!(line.ends_with(b"\n"), "the agent closed the connection");
            serde_json::from_slice(&line).context("reading the agent's reply")
        }

        pub fn state(&mut self) -> Result<State> {
            match self.ask(&Request::State)? {
                Reply::State(state) => Ok(*state),
                Reply::Error(error) => bail!(error),
                _ => bail!("the agent sent no state"),
            }
        }

        pub fn request(&mut self, request: &Request) -> Result<()> {
            match self.ask(request)? {
                Reply::Ok => Ok(()),
                Reply::Error(error) => bail!(error),
                _ => bail!("Unexpected reply from the agent"),
            }
        }

        /// Write the payload immediately after the request line.
        pub fn upload(&mut self, request: &Request, source: &mut impl Read) -> Result<()> {
            let mut line = serde_json::to_vec(request)?;
            line.push(b'\n');
            let stream = self.reader.get_mut();
            let sent = stream
                .write_all(&line)
                .and_then(|()| std::io::copy(&mut source.take(request.payload()), stream));
            if !matches!(sent, Ok(bytes) if bytes == request.payload()) {
                let _ = stream.shutdown(Shutdown::Write);
            }
            // Prefer the agent's reason for rejecting an upload over a broken-pipe error.
            match (self.receive(), sent) {
                (Ok(Reply::Error(error)), _) => bail!(error),
                (Ok(_), Ok(sent)) if sent == request.payload() => Ok(()),
                (Ok(_), Ok(_)) => bail!("The upload ended before the complete file arrived"),
                (Ok(_), Err(error)) => Err(error.into()),
                (Err(error), Ok(_)) => Err(error),
                (Err(_), Err(error)) => Err(error).context("sending to the agent"),
            }
        }
    }

    #[test]
    fn a_timeline_streams_until_the_hub_restarts_without_waking_state_watchers() {
        use iasis_protocol::{PowerSample, Timeline};
        let (server, socket) = UnixStream::pair().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let changes = Watch::default();
        let before = changes.count();
        thread::scope(|scope| {
            let service = scope.spawn(|| {
                let windows = Mutex::new(
                    [(7, [10, 20]), (7, [20, 30]), (7, [20, 30]), (1, [0, 10])].into_iter(),
                );
                converse(
                    server,
                    &changes,
                    |_, _| unreachable!(),
                    |_, _, _, _| unreachable!(),
                    || unreachable!(),
                    |hub, cursor| {
                        assert_eq!(hub, "test");
                        let (boot, times) =
                            windows.lock().unwrap().next().context("disconnected")?;
                        cursor.read(
                            &crate::host::TimelineBatch {
                                next: Instant::now(),
                                status: None,
                                trace: Timeline {
                                    boot,
                                    samples: times
                                        .into_iter()
                                        .map(|ms| PowerSample {
                                            ms,
                                            mv: [None; PORT_COUNT],
                                            power: [None; PORT_COUNT],
                                            current: None,
                                        })
                                        .collect(),
                                },
                            },
                            chrono::Utc::now(),
                        )
                    },
                )
            });
            let mut client = Client {
                reader: BufReader::new(socket),
            };
            let reply = client
                .ask(&Request::Timeline {
                    hub: "test".into(),
                    port: Port::ALL[1],
                    samples: true,
                })
                .unwrap();
            let Reply::Timeline(initial) = reply else {
                panic!("expected initial reading")
            };
            assert!(initial.samples.is_empty());
            assert_eq!(initial.average_mv, None);
            let Reply::Timeline(timeline) = client.receive().unwrap() else {
                panic!("expected samples")
            };
            assert_eq!(timeline.samples.len(), 1);
            let Reply::Error(error) = client.receive().unwrap() else {
                panic!("expected the restart")
            };
            assert_eq!(error, "The hub restarted");
            // On Windows a pending socket read needs the peer's EOF.
            drop(client);
            service.join().unwrap().unwrap();
        });
        assert_eq!(before, changes.count());
    }

    #[test]
    fn closing_a_plan_cancels_the_batch_without_submitting_a_job() {
        use iasis_api::PairingPrompt::{Trust, Unlock};
        let (server, socket) = UnixStream::pair().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let changes = Watch::default();
        thread::scope(|scope| {
            let service = scope.spawn(|| {
                let _ = converse(
                    server,
                    &changes,
                    |_, _| panic!("unexpected job submission"),
                    |_, operation, _, prep| {
                        assert_eq!(operation, Operation::Restore);
                        let seen = changes.count();
                        for port in 1..=4 {
                            prep.prompt(port, Some(Trust));
                        }
                        prep.prompt(4, Some(Unlock));
                        for port in 1..=3 {
                            prep.prompt(port, None);
                        }
                        changes.wait(seen, Some(Instant::now() + Duration::from_secs(3)));
                        assert!(prep.check().is_err());
                        bail!("cancelled")
                    },
                    State::default,
                    |_, _| unreachable!(),
                );
            });
            let mut client = Client {
                reader: BufReader::new(socket),
            };
            let first = client
                .ask(&Request::Plan {
                    hubs: vec![],
                    operation: Operation::Restore,
                    options: RestoreOptions::default(),
                })
                .unwrap();
            let Reply::Preparing(mixed) = client.receive().unwrap() else {
                panic!("expected an instruction for both prompts");
            };
            let last = client.receive().unwrap();
            assert_eq!(first, Reply::Preparing(Trust.recovery_instruction().into()));
            assert_eq!(last, Reply::Preparing(Unlock.recovery_instruction().into()));
            assert!(!mixed.is_empty());
            assert_ne!(mixed, Trust.recovery_instruction());
            assert_ne!(mixed, Unlock.recovery_instruction());
            drop(client);
            service.join().unwrap();
        });
    }

    #[test]
    fn a_short_upload_delivers_eof_and_the_agents_reply() {
        let (server, stream) = UnixStream::pair().unwrap();
        server
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let server = thread::spawn(move || {
            converse(
                server,
                &Watch::default(),
                |request, payload| {
                    assert_eq!(request.payload(), 8);
                    let mut bytes = Vec::new();
                    payload.read_to_end(&mut bytes).unwrap();
                    assert_eq!(bytes, b"ipsw");
                    Reply::Error("received 4 of 8 bytes".into())
                },
                |_, _, _, _| unreachable!(),
                State::default,
                |_, _| unreachable!(),
            )
            .unwrap();
        });
        let mut client = Client {
            reader: BufReader::new(stream),
        };
        let request = Request::Import {
            name: "Mini.ipsw".into(),
            bytes: 8,
        };
        let error = client.upload(&request, &mut &b"ipsw"[..]).unwrap_err();
        server.join().unwrap();
        assert_eq!(error.to_string(), "received 4 of 8 bytes");
    }

    #[test]
    fn a_new_connection_can_follow_a_job_after_the_submitter_and_hub_leave() {
        let changes = Arc::new(Watch::default());
        let dir = tempfile::tempdir().unwrap();
        let models = Arc::new(Models::default());
        let jobs = Mutex::new(Jobs::open(dir.path().join("last-job"), models.clone()));
        jobs.lock().unwrap().allocate(1).unwrap();
        let run = Run::restore(
            &TargetTracker {
                hub_serial: 4,
                port: Port::ALL[2],
                ecid: 42,
            },
            3,
            Operation::Restore,
            None,
            changes.clone(),
        );
        thread::scope(|scope| {
            let (server, socket) = UnixStream::pair().unwrap();
            let service = scope.spawn(|| {
                converse(
                    server,
                    &changes,
                    |_, _| {
                        jobs.lock().unwrap().register([(1, run.clone())]).unwrap();
                        Reply::Jobs(vec![1])
                    },
                    |_, _, _, _| unreachable!(),
                    State::default,
                    |_, _| unreachable!(),
                )
            });
            let mut client = Client {
                reader: BufReader::new(socket),
            };
            let reply = client
                .ask(&Request::Revive {
                    hubs: vec![],
                    latest: false,
                })
                .unwrap();
            let Reply::Jobs(ids) = reply else {
                panic!("missing job IDs")
            };
            drop(client);
            service.join().unwrap().unwrap();
            models.remember_serial(42, "ORIGINAL");
            models.remember_serial(43, "REPLACEMENT");
            run.start();
            run.complete();
            let (server, socket) = UnixStream::pair().unwrap();
            scope.spawn(|| {
                converse(
                    server,
                    &changes,
                    |_, _| Reply::Ok,
                    |_, _, _, _| unreachable!(),
                    || State {
                        jobs: job_records(jobs.lock().unwrap().recent(), &[], |_| {
                            Default::default()
                        }),
                        ..State::default()
                    },
                    |_, _| unreachable!(),
                )
                .unwrap()
            });
            let mut viewer = Client {
                reader: BufReader::new(socket),
            };
            let Reply::State(state) = viewer.ask(&Request::Watch).unwrap() else {
                panic!("missing snapshot")
            };
            assert!(state.hubs.is_empty());
            assert_eq!(state.jobs[0].id, ids[0]);
            assert_eq!(state.jobs[0].run.ecid.as_deref(), Some("000000000000002a"));
            assert_eq!(state.jobs[0].serial.as_deref(), Some("ORIGINAL"));
            assert!(state.jobs[0].succeeded());
        });
    }

    #[test]
    fn a_watch_ends_when_its_client_leaves_an_unchanging_agent() {
        let (server, client) = UnixStream::pair().unwrap();
        let changes = Arc::new(Watch::default());
        let (ended, end) = std::sync::mpsc::channel();
        let serving = {
            let changes = changes.clone();
            thread::spawn(move || {
                let result = converse(
                    server,
                    &changes,
                    |_, _| Reply::Ok,
                    |_, _, _, _| unreachable!(),
                    State::default,
                    |_, _| unreachable!(),
                );
                let _ = ended.send(());
                result
            })
        };
        let mut client = Client {
            reader: BufReader::new(client),
        };
        assert!(matches!(
            client.ask(&Request::Watch).unwrap(),
            Reply::State(_)
        ));
        // Nothing changes, so only the closed socket can end the watch.
        let before = changes.count();
        assert!(end.recv_timeout(Duration::from_millis(200)).is_err());
        assert_eq!(changes.count(), before);
        drop(client);
        end.recv_timeout(Duration::from_secs(5))
            .expect("the watch outlived its client");
        serving.join().unwrap().unwrap();
    }
}

pub use socket::Client;

#[cfg(test)]
mod tests {
    use super::*;
    use iasis_protocol::{PortState, Status};

    #[test]
    fn only_one_agent_can_recover_jobs_before_listening() {
        let home = tempfile::tempdir().unwrap();
        let lock = lock_agent(home.path()).unwrap();
        assert!(lock_agent(home.path()).is_err());
        drop(lock);
        lock_agent(home.path()).unwrap();
    }

    fn restorable_port() -> Status {
        let mut status = Status {
            host: Some(iasis_protocol::HostSession {
                id: 1,
                restore_ready: true,
                internet_sharing: false,
                restore_remaining_secs: None,
            }),
            ..Status::default()
        };
        status.ports[0].state = PortState::Contract;
        status.ports[0].restore_access = iasis_protocol::RestoreAccess::EnterDfu;
        status.ports[0].debug_actions =
            iasis_protocol::DebugActions::Listed([0x0106, 0x0606, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        status
    }

    #[test]
    fn the_hub_button_reports_skipped_ports_and_keeps_only_unambiguous_devices() {
        let p = Port::ALL;
        let models = Models::default();
        let found = button_results(
            vec![
                (p[0], Ok(1)),
                (p[1], Err(anyhow::anyhow!("Disconnected."))),
                (p[2], Ok(2)),
                (p[3], Ok(2)),
            ],
            &models,
        )
        .unwrap();
        assert_eq!(found.ecids, [1, 0, 0, 0, 0]);
        assert_eq!(
            found.skipped,
            [
                "Skipped port 2. Disconnected.",
                "Skipped port 3. The same ECID appeared on multiple ports.",
                "Skipped port 4. The same ECID appeared on multiple ports.",
            ]
        );
        let error = button_results(vec![(p[0], Ok(1)), (p[1], Ok(1))], &models)
            .unwrap_err()
            .to_string();
        assert!(error.contains("Skipped port 1.") && error.contains("Skipped port 2."));
    }

    #[test]
    fn cycling_a_supply_does_not_make_it_a_usb_target() {
        use crate::dfu::tests::{snapshot, status};
        use iasis_protocol::{PortState, PowerPolicy, Setpoint};

        let mut status = status();
        status.ports[0].state = PortState::Supplying;
        status.ports[0].orientation = None;
        status.ports[0].power_policy = PowerPolicy::Supply(Setpoint {
            millivolts: 4200,
            milliamps: 1000,
        });
        let target = Target {
            port: Port::ALL[0],
            generation: status.ports[0].generation,
            ecid: None,
        };
        assert_eq!(status.ready_mask() & 1, 0);
        assert!(check_power_cycle(&status, &snapshot(), &[target]).is_ok());
        status.input_fault = true;
        assert!(check_power_cycle(&status, &snapshot(), &[target]).is_err());
    }

    #[test]
    fn a_power_cycle_accepts_a_device_without_usb_but_rejects_a_known_replacement() {
        use crate::dfu::tests::{apple, snapshot, status};
        use iasis_protocol::{AppleMode, PortState};

        let mut status = status();
        status.ports[0].state = PortState::Ready;
        let target = Target {
            port: Port::ALL[0],
            generation: status.ports[0].generation,
            ecid: None,
        };
        let mut usb = snapshot();
        assert!(check_power_cycle(&status, &usb, &[target]).is_ok());
        let mut device = apple(AppleMode::Booted, 0x12ab, Some(2));
        device.topology = usb.ports[0].usb2.clone();
        usb.ports[0].devices.push(device);
        let selected = Target {
            ecid: Some(2),
            ..target
        };
        assert!(check_power_cycle(&status, &usb, &[selected]).is_ok());
        let replaced = Target {
            ecid: Some(1),
            ..target
        };
        assert!(check_power_cycle(&status, &usb, &[replaced]).is_err());
        status.ports[0].pd_transition = true;
        assert!(check_power_cycle(&status, &usb, &[selected]).is_err());
    }

    #[test]
    fn a_known_serial_does_not_override_a_missing_restore_prerequisite() {
        use crate::dfu::tests::{apple, snapshot, status};
        use iasis_protocol::{AppleMode, PortState};
        let mut status = status();
        status.ports[1] = status.ports[0];
        status.ports[1].state = PortState::Ready;
        let mut usb = snapshot();
        let devices = [
            apple(AppleMode::Dfu, 0x1227, Some(1)),
            apple(AppleMode::Booted, 0x12ab, Some(2)),
        ];
        let mut results = Vec::new();
        for (slot, mut device) in usb.ports.iter_mut().zip(devices) {
            device.topology = slot.usb2.clone();
            slot.devices.push(device);
        }
        let missing = |mode| {
            (mode == AppleMode::Booted).then(|| iasis_api::Prerequisite {
                id: "apple-devices".into(),
                name: "Apple Devices".into(),
                reason: "Open Apple Devices.".into(),
                url: None,
            })
        };
        for port in &Port::ALL[..2] {
            let ecid = crate::identity::confirmation_ecid(&usb, *port).unwrap();
            let ready = crate::dfu::assess(*port, &status, &usb)
                .can_confirm(&status.ports[port.index()], missing);
            results.push((
                *port,
                ready
                    .map(|ready| {
                        assert!(ready);
                        ecid
                    })
                    .map_err(anyhow::Error::msg),
            ));
        }
        let plan = button_results(results, &Models::default()).unwrap();
        assert_eq!(plan.ecids, [1, 0, 0, 0, 0]);
        assert_eq!(plan.skipped, ["Skipped port 2. Open Apple Devices."]);

        let hub = Arc::new(Attendance::new(1, Arc::default()));
        let result = submit_confirmed(
            &[1, 2],
            std::iter::once((hub, status, usb)),
            &Models::default(),
            &FirmwareUpdates::default(),
            missing,
            |_, target| Ok(target.ecid.unwrap()),
        )
        .unwrap();
        assert_eq!(result.jobs, [("0000000000000001".into(), 1)].into());
        assert_eq!(result.skipped["0000000000000002"], "Open Apple Devices.");
    }

    #[test]
    fn preparation_and_revive_require_distinct_devices_across_hubs() {
        let models = Models::default();
        let group = |serial: u64, ecid| Selection {
            hub: format!("{serial:016X}"),
            session: 1,
            targets: vec![Target {
                port: Port::ALL[0],
                generation: 1,
                ecid,
            }],
        };
        check_batch(&[group(1, None), group(2, None)], &models).unwrap();
        check_batch(&[group(1, Some(7)), group(2, Some(8))], &models).unwrap();
        assert!(check_batch(&[group(1, Some(7)), group(1, Some(8))], &models).is_err());
        let error = check_batch(&[group(1, Some(7)), group(2, Some(7))], &models).unwrap_err();
        assert!(error.to_string().contains("same ECID"));

        let mut device = crate::dfu::tests::apple(iasis_protocol::AppleMode::Dfu, 0x1227, Some(8));
        device.apple.as_mut().unwrap().hardware = Some((0x8012, 12));
        models.remember(8, &device);
        let error = check_batch(&[group(1, Some(7)), group(2, Some(8))], &models).unwrap_err();
        assert!(error.to_string().contains("T2"));
    }

    #[test]
    fn an_ecid_alone_can_rule_out_a_known_firmware_only_target() {
        let models = Models::default();
        let mut device = crate::dfu::tests::apple(iasis_protocol::AppleMode::Dfu, 0x1227, Some(1));
        device.apple.as_mut().unwrap().hardware = Some((0x8012, 12));
        models.remember(1, &device);
        let found =
            button_results(vec![(Port::ALL[0], Ok(1)), (Port::ALL[1], Ok(2))], &models).unwrap();
        assert_eq!(found.ecids, [0, 2, 0, 0, 0]);
        assert_eq!(found.skipped.len(), 1);
        assert!(found.skipped[0].starts_with("Skipped port 1. A T2 firmware restore"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn confirmed_ecids_cannot_start_a_job_from_cached_kis_alone() {
        use crate::dfu::tests::{apple, snapshot, status};
        use iasis_protocol::AppleMode;
        let mut usb = snapshot();
        let mut status = status();
        status.ports[0].generation = 8;
        status.ports[1] = status.ports[0];
        usb.ports[0]
            .devices
            .push(apple(AppleMode::KisDfu, 0x1881, Some(42)));
        let mut peer = apple(AppleMode::Dfu, 0x1227, Some(43));
        peer.topology = usb.ports[1].usb2.clone();
        usb.ports[1].devices.push(peer);

        // USB still shows the old ECID on a new generation. No live link can prove it.
        let hub = Arc::new(Attendance::new(8, Arc::default()));
        let result = submit_confirmed(
            &[42, 43],
            std::iter::once((hub, status, usb)),
            &Models::default(),
            &FirmwareUpdates::default(),
            |_| None,
            |_, target| {
                assert_eq!(target.ecid, Some(43));
                Ok(7)
            },
        )
        .unwrap();
        assert!(result.skipped["000000000000002a"].contains("disconnected"));
        assert_eq!(result.jobs, [("000000000000002b".into(), 7)].into());
    }

    #[test]
    fn explicit_confirmation_skips_the_t2_and_submits_the_ipad() {
        use crate::dfu::tests::{apple, snapshot, status};
        use iasis_protocol::AppleMode;
        let sample = || {
            let mut usb = snapshot();
            for (index, chip, board) in [(0, 0x8012, 12), (1, 0x8103, 20)] {
                let slot = &mut usb.ports[index];
                let mut device = apple(AppleMode::Dfu, 0x1227, Some(index as u64 + 1));
                device.topology = slot.usb2.clone();
                device.apple.as_mut().unwrap().hardware = Some((chip, board));
                slot.devices.push(device);
            }
            std::iter::once((Arc::new(Attendance::new(8, Arc::default())), status(), usb))
        };
        let submit = |ids: &[u64]| {
            submit_confirmed(
                ids,
                sample(),
                &Models::default(),
                &FirmwareUpdates::default(),
                |_| None,
                |_, target| {
                    assert_eq!(target.port, Port::ALL[1]);
                    Ok(target.ecid.unwrap())
                },
            )
        };
        let result = submit(&[1, 2]).unwrap();
        assert_eq!(result.jobs, [("0000000000000002".into(), 2)].into());
        assert!(result.skipped["0000000000000001"].contains("T2"));
        assert!(submit(&[1]).unwrap().jobs.is_empty());
        assert!(submit(&[2, 2]).is_err());
    }

    #[test]
    fn direct_and_debug_usb_paths_on_one_connector_start_one_job() {
        let hub = Arc::new(Attendance::new(1, Arc::default()));
        let sample = (
            hub,
            crate::dfu::tests::status(),
            crate::dfu::tests::dual_path_restore(),
        );
        let mut started = Vec::new();
        let result = submit_confirmed(
            &[0x1234],
            std::iter::once(sample),
            &Models::default(),
            &FirmwareUpdates::default(),
            |_| None,
            |_, target| {
                started.push(target.port);
                Ok(7)
            },
        )
        .unwrap();
        assert_eq!(started, [Port::ALL[0]]);
        assert_eq!(result.jobs, [("0000000000001234".into(), 7)].into());
        assert!(result.skipped.is_empty());
    }

    #[test]
    fn submitting_a_snapshot_resolves_each_ecid_at_its_current_port() {
        let confirmed = [1, 2, 3, 4, 5];
        let present = |ids: &[u64], busy: Option<u64>| {
            let samples = ids
                .chunks(Port::ALL.len())
                .enumerate()
                .map(|(hub, attached)| {
                    let mut usb = crate::dfu::tests::snapshot();
                    let mut status = Status::default();
                    for (slot, &ecid) in usb.ports.iter_mut().zip(attached) {
                        status.ports[slot.port.index()].generation =
                            10 + u32::from(slot.port.number());
                        if ecid != 0 {
                            let mut device = crate::dfu::tests::apple(
                                iasis_protocol::AppleMode::Dfu,
                                0x1227,
                                Some(ecid),
                            );
                            device.topology = slot.usb2.clone();
                            slot.devices.push(device);
                        }
                    }
                    (
                        Arc::new(Attendance::new(hub as u64, Arc::default())),
                        status,
                        usb,
                    )
                });
            let mut started = Vec::new();
            let jobs = submit_confirmed(
                &confirmed,
                samples,
                &Models::default(),
                &FirmwareUpdates::default(),
                |_| None,
                |hub, target| {
                    let ecid = target.ecid.unwrap();
                    ensure!(Some(ecid) != busy, "device busy");
                    assert_eq!(target.generation, 10 + u32::from(target.port.number()));
                    started.push((ecid, hub.work.hub * 5 + u64::from(target.port.number())));
                    Ok(ecid)
                },
            )
            .unwrap();
            assert_eq!(jobs.jobs.len() + jobs.skipped.len(), confirmed.len());
            for id in confirmed {
                let key = format!("{id:016x}");
                if started.iter().any(|(ecid, _)| *ecid == id) {
                    assert_eq!(jobs.jobs[&key], id);
                } else {
                    let reason = &jobs.skipped[&key];
                    if busy == Some(id) {
                        assert!(reason.contains("busy"));
                    } else if ids.contains(&id) {
                        assert!(reason.contains("multiple ports"));
                    } else {
                        assert!(reason.contains("no longer available"));
                    }
                }
            }
            started
        };
        assert_eq!(
            present(&[2, 1, 6, 4, 5, 3], Some(4)),
            [(2, 1), (1, 2), (5, 5), (3, 6)]
        );
        let present = |ids: &[u64]| present(ids, None);
        let five = vec![(1, 1), (2, 2), (3, 3), (4, 4), (5, 5)];
        assert_eq!(present(&confirmed), five);
        assert_eq!(present(&[1, 2, 0, 4, 5]), [(1, 1), (2, 2), (4, 4), (5, 5)]);
        assert_eq!(present(&[1, 2, 6, 4, 5]), [(1, 1), (2, 2), (4, 4), (5, 5)]);
        assert_eq!(present(&[1, 2, 3, 4, 5, 6]), five);
        assert_eq!(
            present(&[2, 1, 3, 4, 5]),
            [(2, 1), (1, 2), (3, 3), (4, 4), (5, 5)]
        );
        assert_eq!(present(&[1, 1, 3, 4, 5]), [(3, 3), (4, 4), (5, 5)]);
        assert_eq!(present(&[1, 1, 3, 4, 5, 1]), [(3, 3), (4, 4), (5, 5)]);
        assert!(present(&[]).is_empty());
    }

    #[test]
    fn submission_only_probes_unidentified_idle_devices() {
        use crate::dfu::tests::{apple, snapshot};
        use iasis_protocol::{AppleMode, OperationPhase, OperationStatus};
        let mut usb = snapshot();
        let mut status = Status::default();
        for slot in &mut usb.ports[..4] {
            let id = (slot.port == Port::ALL[2]).then_some(42);
            let mut device = apple(AppleMode::Booted, 0x1903, id);
            device.topology = slot.usb2.clone();
            slot.devices.push(device);
        }
        let mut slots = Port::ALL.map(|_| job::PortSlot::default());
        slots[0].command = true;
        status.ports[1].operation = Some(OperationStatus {
            kind: iasis_protocol::JobKind::Restore,
            ecid: 2,
            phase: OperationPhase::Running,
            progress: 10,
        });
        assert_eq!(missing_identities(&usb, &status, &slots), 1 << 3);
    }

    #[test]
    fn an_update_excludes_device_work_on_a_downstream_hub_in_either_order() {
        let child = Arc::new(Attendance::new(2, Arc::default()));
        let mut updating = FirmwareUpdates::default();
        let path = |ports: &[u8]| crate::Topology {
            bus: "1".to_owned(),
            port_chain: ports.to_vec(),
        };
        let parent = path(&[4, 6]);
        let enumerated = BTreeMap::from([(2, path(&[4, 1, 3, 6]))]);
        assert!(child.link().is_none());
        assert!(!downstream_hub(
            Some(&path(&[4, 2, 6])),
            None,
            &child,
            &enumerated
        ));
        let chain = [child.clone()]
            .into_iter()
            .filter(|hub| downstream_hub(Some(&parent), None, hub, &enumerated))
            .collect::<Vec<_>>();
        let chain = chain.as_slice();
        let run = Run::restore(
            &TargetTracker {
                hub_serial: 2,
                port: Port::ALL[0],
                ecid: 42,
            },
            2,
            Operation::Restore,
            None,
            Arc::default(),
        );
        child.work.ports.lock().unwrap()[0] = job::PortSlot::new(run.clone());
        assert!(begin_update(&mut updating, 1, None, None, None, chain).is_err());
        run.start();
        run.complete();
        begin_update(&mut updating, 1, None, None, None, chain).unwrap();
        assert!(available(&updating, 2).is_err());
        assert!(available(&updating, 3).is_ok());
        updating.remove(&1);
        assert!(available(&updating, 2).is_ok());
    }

    #[test]
    fn an_update_keeps_its_path_during_the_bootloader_disconnect() {
        let path = |ports: &[u8]| {
            Some(crate::Topology {
                bus: "1".to_owned(),
                port_chain: ports.to_vec(),
            })
        };
        let mut updates = FirmwareUpdates::default();
        let mut start =
            |serial, ports: &[u8]| begin_update(&mut updates, serial, path(ports), None, None, &[]);
        start(2, &[4, 1, 3, 6]).unwrap();
        assert!(start(1, &[4, 6]).is_err());
        assert!(start(3, &[4, 1, 3, 2, 6]).is_err());
        start(4, &[4, 1, 4, 6]).unwrap();
        updates.remove(&2);
        begin_update(&mut updates, 5, path(&[4, 1, 3, 6]), None, None, &[]).unwrap();
    }

    #[test]
    fn firmware_and_device_work_exclude_each_other_on_the_same_hub() {
        let hub = Attendance::new(3, Arc::default());
        let mut updating = FirmwareUpdates::default();
        let run = Run::restore(
            &TargetTracker {
                hub_serial: 3,
                port: Port::ALL[0],
                ecid: 42,
            },
            2,
            Operation::Restore,
            None,
            Arc::default(),
        );
        hub.work.ports.lock().unwrap()[0] = job::PortSlot::new(run.clone());
        assert!(begin_update(&mut updating, 3, None, Some(&hub), None, &[]).is_err());
        run.start();
        run.complete();
        let mut status = Status::default();
        status.ports[1].ecid = Some(44);
        let mut snapshot = crate::dfu::tests::snapshot();
        for (index, mode, ecid) in [
            (0, iasis_protocol::AppleMode::Dfu, 42),
            (1, iasis_protocol::AppleMode::PortDfu, 45),
        ] {
            let port = &mut snapshot.ports[index];
            let mut device = crate::dfu::tests::apple(mode, 0x1227, Some(ecid));
            device.topology = port.usb2.clone();
            port.devices.push(device);
        }
        let sample = (status, snapshot);
        begin_update(&mut updating, 3, None, Some(&hub), Some(sample), &[]).unwrap();
        assert!(available(&updating, 3).is_err());
        for id in [42, 44] {
            assert!(unavailable_device(id, &updating).contains("updating"));
        }
        for id in [43, 45] {
            assert!(unavailable_device(id, &updating).contains("no longer available"));
        }
        assert!(begin_update(&mut updating, 3, None, Some(&hub), None, &[]).is_err());
        assert!(available(&updating, 4).is_ok());
        updating.remove(&3);
        assert!(available(&updating, 3).is_ok());
    }

    #[test]
    fn a_restart_never_reassigns_an_issued_job_id() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("last-job");
        let open = || Jobs::open(path.clone(), Arc::default());
        assert_eq!(open().allocate(2).unwrap(), 1..=2);
        let mut restarted = open();
        assert!(restarted.recent().is_empty());
        assert_eq!(restarted.allocate(1).unwrap(), 3..=3);
        fs::write(&path, "incomplete").unwrap();
        assert!(open().allocate(1).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "incomplete");
        assert!(
            Jobs::open(dir.path().join("missing/last-job"), Arc::default())
                .allocate(1)
                .is_err()
        );
    }

    #[test]
    fn a_job_that_cannot_be_recorded_cannot_start() {
        let dir = tempfile::tempdir().unwrap();
        let mut jobs = Jobs::open(dir.path().join("last-job"), Arc::default());
        let id = jobs.allocate(1).unwrap().next().unwrap();
        fs::create_dir(jobs.path(id)).unwrap();
        let run = Run::restore(
            &TargetTracker {
                hub_serial: 1,
                port: Port::ALL[0],
                ecid: 42,
            },
            1,
            Operation::Restore,
            None,
            Arc::default(),
        );
        let peer = Run::restore(
            &TargetTracker {
                hub_serial: 1,
                port: Port::ALL[1],
                ecid: 43,
            },
            1,
            Operation::Restore,
            None,
            Arc::default(),
        );
        let second = jobs.allocate(1).unwrap().next().unwrap();
        let error = jobs.register([(second, peer), (id, run)]).unwrap_err();
        assert!(error.to_string().contains("Couldn't save job"));
        assert!(jobs.recent().is_empty() && !jobs.owns(42) && !jobs.owns(43));
        assert!(!jobs.path(second).exists());
        assert!(jobs.path(id).is_dir());
    }

    #[test]
    fn only_usb_removal_counts_as_a_hub_disconnect() {
        let hub = Attendance::new(1, Arc::default());
        assert!(hub.set_present(true));
        let connected = hub.disconnects();
        // A missing host session while the hub is still enumerated is normal across sleep.
        assert!(hub.link().is_none());
        assert!(!hub.set_present(true));
        assert_eq!(hub.disconnects(), connected);
        assert!(hub.set_present(false));
        assert!(!hub.set_present(false));
        assert!(hub.set_present(true));
        assert_eq!(hub.disconnects(), connected + 1);
    }

    #[test]
    fn a_restart_interrupts_each_unfinished_job_without_claiming_its_port() {
        use iasis_api::{EraseVerdict, OperationState, SetupLanguage, StepState};
        let dir = tempfile::tempdir().unwrap();
        let open = || Jobs::open(dir.path().join("last-job"), Arc::default());
        let mut jobs = open();
        let setup = SetupOptions {
            region: SetupLanguage {
                language: "en-AU".into(),
                locale: "en_AU".into(),
            },
            enroll: false,
        };
        let erase = EraseVerdict::Confirmed {
            evidence: "checkpoint".into(),
        };
        thread::scope(|threads| {
            for id in jobs.allocate(4).unwrap() {
                let tracker = TargetTracker {
                    hub_serial: 1,
                    port: Port::ALL[id as usize - 1],
                    ecid: 40 + id,
                };
                let run = Run::restore(
                    &tracker,
                    12,
                    Operation::Restore,
                    (id != 4).then_some(&setup),
                    Arc::default(),
                );
                jobs.register([(id, run.clone())]).unwrap();
                let erase = erase.clone();
                threads.spawn(move || {
                    run.start();
                    run.erase(&erase);
                    if id >= 3 {
                        run.complete();
                    }
                });
            }
        });
        let finished = jobs.entries[3].1.finished_at().unwrap();
        drop(jobs);
        // A damaged neighbour must not discard the other results.
        fs::write(dir.path().join("jobs/0.json"), b"{").unwrap();
        let mut jobs = open();
        let hubs = jobs.recover(&Arc::default());
        let records = job_records(jobs.recent(), &[], |_| Default::default());
        assert_eq!(records.len(), 4);
        for (index, record) in records.iter().take(2).enumerate() {
            assert_eq!(record.id, index as u64 + 1);
            assert_eq!(record.operations[0].state, OperationState::Unconfirmed);
            let step = &record.run.steps[0];
            assert_eq!(step.state, StepState::Unconfirmed);
            assert!(
                step.error
                    .as_deref()
                    .unwrap()
                    .contains("agent stopped during the restore")
            );
            assert_eq!(step.erase.as_ref(), Some(&erase));
            let detail = record.operations[0].detail.as_deref().unwrap();
            assert!(
                detail.contains("Erase confirmed")
                    && detail.contains(step.error.as_deref().unwrap())
            );
            assert!(
                record.run.steps[1..]
                    .iter()
                    .all(|s| s.state == StepState::Skipped)
            );
            assert!(!jobs.owns(record.run.device_ecid().unwrap()));
            let slots = hubs[&1].work.ports.lock().unwrap();
            let slot = &slots[index];
            slot.require_idle(record.port).unwrap();
            let mut row =
                serde_json::from_str::<State>(include_str!("../../api/fixtures/state.json"))
                    .unwrap()
                    .hubs[0]
                    .ports[index]
                    .clone();
            row.occupied = true;
            row.generation = 12;
            row.ecid = record.run.ecid.clone();
            slot.describe(&mut row);
            assert_eq!(row.job, Some(record.id));
            row.ecid = Some("0000000000000099".into());
            slot.describe(&mut row);
            assert!(row.job.is_none() && row.operations.is_empty());
        }
        assert_eq!(records[2].run.steps[0].state, StepState::Complete);
        assert_eq!(records[2].run.steps[1].state, StepState::Unconfirmed);
        assert_eq!(records[2].operations[0].state, OperationState::Complete);
        assert_eq!(records[2].operations[1].state, OperationState::Unconfirmed);
        assert_eq!(records[3].finished_at, Some(finished));
        assert!(records[3].succeeded());

        // A second restart must neither change the results nor put them back on the ports.
        let mut again = open();
        assert!(again.recover(&Arc::default()).is_empty());
        assert_eq!(
            job_records(again.recent(), &[], |_| Default::default()),
            records
        );
        assert_eq!(again.allocate(1).unwrap(), 5..=5);
    }

    #[test]
    fn recent_jobs_keep_the_serial_known_at_completion_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("last-job");
        let models = Arc::new(Models::default());
        let mut jobs = Jobs::open(path.clone(), models.clone());
        for id in jobs.allocate(2).unwrap() {
            let tracker = TargetTracker {
                hub_serial: 1,
                port: Port::ALL[0],
                ecid: 40 + id,
            };
            let run = Run::restore(&tracker, 1, Operation::Restore, None, Arc::default());
            jobs.register([(id, run.clone())]).unwrap();
            run.start();
            if id == 1 {
                models.remember_serial(41, "ORIGINAL");
            }
            run.complete();
        }
        drop(jobs);
        let fresh = Arc::new(Models::default());
        let mut jobs = Jobs::open(path, fresh.clone());
        jobs.recover(&Arc::default());
        assert!(fresh.serial(41).is_none());
        let restored = job_records(jobs.recent(), &[], |_| Default::default());
        assert_eq!(restored[0].serial.as_deref(), Some("ORIGINAL"));
        assert_eq!(restored[1].serial, None);
        fresh.remember_serial(42, "REPLACEMENT");
        let updated = job_records(jobs.recent(), &[], |_| Default::default());
        assert_eq!(updated[0], restored[0]);
        assert_eq!(updated[1].serial.as_deref(), Some("REPLACEMENT"));
    }

    #[test]
    fn retained_results_are_bounded_and_active_jobs_survive_eviction() {
        let dir = tempfile::tempdir().unwrap();
        let mut jobs = Jobs::open(dir.path().join("last-job"), Arc::default());
        jobs.allocate(RECENT_JOBS + 6).unwrap();
        let run = || {
            Run::restore(
                &TargetTracker {
                    hub_serial: 1,
                    port: Port::ALL[0],
                    ecid: 11,
                },
                2,
                Operation::Restore,
                None,
                Arc::default(),
            )
        };
        let active = run();
        let active_id = 1;
        jobs.register([(active_id, active.clone())]).unwrap();
        for id in 2..=RECENT_JOBS + 6 {
            let r = run();
            jobs.register([(id as u64, r.clone())]).unwrap();
            r.start();
            r.complete();
        }
        let recent = jobs.recent();
        assert_eq!(recent.len(), RECENT_JOBS + 1);
        assert_eq!(recent[0].0, active_id);
        assert!(jobs.owns(11));
        assert_eq!(recent[1].0, 7);
        active.start();
        active.complete();
        assert!(!jobs.owns(11));
        let results = jobs.recent();
        assert_eq!(results.len(), RECENT_JOBS);
        assert!(results.iter().any(|(id, run)| {
            *id == active_id
                && run
                    .snapshot()
                    .operations()
                    .iter()
                    .all(|op| op.state == iasis_api::OperationState::Complete)
        }));
        assert!(results.iter().all(|(id, _)| *id != 7));
        assert_eq!(
            fs::read_dir(dir.path().join("jobs")).unwrap().count(),
            RECENT_JOBS
        );
        let mut restarted = Jobs::open(dir.path().join("last-job"), Arc::default());
        assert!(restarted.recover(&Arc::default()).is_empty());
        assert_eq!(restarted.recent().len(), RECENT_JOBS);
    }

    #[test]
    fn turning_off_during_a_supply_edit_keeps_both_reservations_until_released() {
        use CommandKind::{Disable, SetSupply};

        let work = Arc::new(Work::new(3, Arc::default()));
        let port = Port::ALL[0];
        let switchable = |enabled, allowed, fault| {
            let mut row = view::hub(3, &view::tests::info(), &Status::default())
                .ports
                .remove(0);
            row.enabled = enabled;
            row.switchable = allowed;
            row.fault = fault;
            row.power_cycle = true;
            work.ports.lock().unwrap()[0].describe(&mut row);
            assert!(!row.power_cycle);
            row.switchable
        };
        for off_first in [true, false] {
            let apply = work.reserve(port, SetSupply).unwrap();
            assert!(switchable(true, true, None));
            assert!(!switchable(false, true, None));
            assert!(!switchable(true, false, None));
            assert!(!switchable(true, true, Some("Overcurrent".into())));
            assert!(work.reserve_command(port).is_err());
            assert!(work.reserve(port, SetSupply).is_err());
            let off = work.reserve(port, Disable).unwrap();
            assert!(!switchable(true, true, None));
            assert!(work.reserve(port, Disable).is_err());
            let (first, last) = if off_first {
                (off, apply)
            } else {
                (apply, off)
            };
            drop(first);
            assert!(work.reserve_command(port).is_err());
            assert!(work.ports.lock().unwrap()[0].busy());
            drop(last);
            assert!(work.reserve_command(port).is_ok());
        }
    }

    #[test]
    fn a_command_reserves_its_port_and_excludes_firmware_until_it_finishes() {
        let hub = Attendance::new(3, Arc::default());
        let [first, other, ..] = Port::ALL;
        let command = hub.work.reserve_command(first).unwrap();
        assert!(hub.work.reserve_command(first).is_err());
        assert!(
            hub.work.ports.lock().unwrap()[first.index()]
                .require_idle(first)
                .is_err()
        );
        let second = hub.work.reserve_command(other).unwrap();
        let mut updating = FirmwareUpdates::default();
        assert!(begin_update(&mut updating, 3, None, Some(&hub), None, &[]).is_err());
        drop(command);
        assert!(
            hub.work.ports.lock().unwrap()[first.index()]
                .require_idle(first)
                .is_ok()
        );
        assert!(begin_update(&mut updating, 3, None, Some(&hub), None, &[]).is_err());
        drop(second);
        begin_update(&mut updating, 3, None, Some(&hub), None, &[]).unwrap();
    }

    #[test]
    fn admission_requires_and_saves_every_install_identity_before_launch() {
        let hub = Arc::new(Attendance::new(8, Arc::default()));
        let dir = tempfile::tempdir().unwrap();
        let jobs = Mutex::new(Jobs::open(dir.path().join("last-job"), Arc::default()));
        let admit = |second| {
            let targets = vec![
                Target {
                    port: Port::ALL[0],
                    generation: 9,
                    ecid: Some(41),
                },
                Target {
                    port: Port::ALL[1],
                    generation: 7,
                    ecid: second,
                },
            ];
            reserve(
                &jobs,
                &[(hub.clone(), targets)],
                |_, tracker, generation| {
                    Ok(Run::restore(
                        tracker,
                        generation,
                        Operation::Revive,
                        None,
                        Arc::default(),
                    ))
                },
            )
        };
        assert!(admit(None).is_err());
        assert!(jobs.lock().unwrap().entries.is_empty());
        assert!(
            hub.work
                .ports
                .lock()
                .unwrap()
                .iter()
                .all(|slot| !slot.busy())
        );

        let reserved = admit(Some(42)).unwrap();
        assert_eq!(reserved.len(), 2);
        for ((_, tracker, run), (port, generation, ecid)) in reserved
            .iter()
            .zip([(Port::ALL[0], 9, 41), (Port::ALL[1], 7, 42)])
        {
            assert_eq!(
                (tracker.hub_serial, tracker.port, tracker.ecid),
                (8, port, ecid)
            );
            let id = run.id().unwrap();
            let path = jobs.lock().unwrap().path(id);
            let saved = Run::reopen(id, &path, Arc::default()).unwrap();
            assert_eq!(
                (saved.hub, saved.port, saved.generation),
                (8, port, generation)
            );
            assert_eq!(saved.restoring_ecid(), Some(ecid));
        }
    }

    #[test]
    fn a_busy_port_refuses_the_group_and_preserves_earlier_results() {
        let first = Arc::new(Attendance::new(1, Arc::default()));
        let second = Arc::new(Attendance::new(2, Arc::default()));
        let a = Target {
            port: Port::ALL[0],
            generation: 9,
            ecid: Some(17),
        };
        let b = Target {
            port: Port::ALL[1],
            generation: 10,
            ecid: Some(18),
        };
        let group = [(first.clone(), vec![a]), (second.clone(), vec![b])];
        let new = |_: &Attendance, tracker: &TargetTracker, generation| {
            Ok(Run::restore(
                tracker,
                generation,
                Operation::Restore,
                None,
                Arc::default(),
            ))
        };
        let dir = tempfile::tempdir().unwrap();
        let jobs = Mutex::new(Jobs::open(dir.path().join("last-job"), Arc::default()));
        let previous = reserve(&jobs, &group[..1], new).unwrap().remove(0).2;
        let replacement = Target {
            generation: 10,
            ecid: Some(19),
            ..a
        };
        assert!(
            reserve(
                &jobs,
                &[
                    (second.clone(), vec![b]),
                    (first.clone(), vec![replacement])
                ],
                new
            )
            .is_err()
        );
        assert!(!second.work.ports.lock().unwrap()[b.port.index()].busy());
        previous.stop(iasis_api::StepState::Failed, "Device disconnected".into());
        let manual = Run::setup(
            2,
            b,
            &SetupOptions {
                region: iasis_api::SetupLanguage {
                    language: "en".into(),
                    locale: "en_AU".into(),
                },
                enroll: false,
            },
            Default::default(),
        );
        second.work.ports.lock().unwrap()[b.port.index()].run = Some(manual.clone());
        assert!(reserve(&jobs, &group, new).is_err());
        assert!(Arc::ptr_eq(
            first.work.ports.lock().unwrap()[a.port.index()]
                .run
                .as_ref()
                .unwrap(),
            &previous
        ));
        manual.start();
        manual.checked_setup(&iasis_api::StepKind::SETUP);
        let blocked = {
            let jobs = jobs.lock().unwrap();
            jobs.path(jobs.last + 2)
        };
        fs::create_dir(&blocked).unwrap();
        assert!(reserve(&jobs, &group, new).is_err());
        assert!(Arc::ptr_eq(
            first.work.ports.lock().unwrap()[a.port.index()]
                .run
                .as_ref()
                .unwrap(),
            &previous
        ));
        assert!(Arc::ptr_eq(
            second.work.ports.lock().unwrap()[b.port.index()]
                .run
                .as_ref()
                .unwrap(),
            &manual
        ));
        fs::remove_dir(&blocked).unwrap();

        let reserved = reserve(&jobs, &group, new).unwrap();
        assert_eq!(reserved.len(), 2);
        assert!(reserved.iter().all(|(_, _, work)| work.busy()));
        assert_eq!(
            previous.snapshot().steps[0].error.as_deref(),
            Some("Device disconnected")
        );
    }

    #[test]
    fn manual_recovery_can_precede_the_hubs_restore_access_report() {
        use crate::dfu::tests::{apple, snapshot};
        use iasis_protocol::{AppleMode, RestoreAccess};
        let mut status = restorable_port();
        status.ports[0].restore_access = RestoreAccess::Unavailable;
        status.ports[0].generation = 9;
        let mut usb = snapshot();
        usb.ports[0]
            .devices
            .push(apple(AppleMode::Recovery, 0x1281, Some(42)));
        let selection = Selection {
            hub: "8".into(),
            session: 1,
            targets: vec![Target {
                port: Port::ALL[0],
                generation: 9,
                ecid: Some(42),
            }],
        };
        assert_eq!(status.restore_mask(), 0);
        let hub = Attendance::new(8, Arc::default());
        check_prepared(&hub, &status, &usb, &selection).unwrap();
        status.ports[0].restore_access = RestoreAccess::InRecovery;
        check_prepared(&hub, &status, &usb, &selection).unwrap();
        status.ports[0].pd_transition = true;
        assert!(check_prepared(&hub, &status, &usb, &selection).is_err());
        status.ports[0].pd_transition = false;
        usb.ports[0].devices = vec![apple(AppleMode::Recovery, 0x1281, Some(43))];
        assert!(check_prepared(&hub, &status, &usb, &selection).is_err());
    }

    #[test]
    fn a_swap_behind_the_same_cable_invalidates_a_device_command() {
        use crate::dfu::tests::{apple, snapshot};
        let mut status = restorable_port();
        status.ports[0].generation = 2;
        status.ports[0].ecid = Some(101);
        let target = Target {
            port: Port::ALL[0],
            generation: 2,
            ecid: Some(101),
        };
        let mut usb = snapshot();
        let mut device = apple(iasis_protocol::AppleMode::Booted, 0x1903, Some(202));
        device.topology = usb.ports[0].usb2.clone();
        usb.ports[0].devices.push(device);
        assert!(
            check_targets(&status, &usb, &[target])
                .unwrap_err()
                .to_string()
                .contains("different device")
        );
        assert!(
            check_targets(
                &status,
                &usb,
                &[Target {
                    ecid: None,
                    ..target
                }]
            )
            .is_ok()
        );
    }

    #[test]
    fn a_device_seen_elsewhere_overrides_a_cable_that_still_looks_attached() {
        use crate::dfu::tests::{apple, snapshot};
        let mut status = restorable_port();
        let mut usb = snapshot();
        let selected = Target {
            port: Port::ALL[0],
            generation: status.ports[0].generation,
            ecid: Some(101),
        };
        let mut moved = apple(iasis_protocol::AppleMode::Booted, 0x1903, Some(101));
        moved.topology = usb.ports[1].usb2.clone();
        usb.ports[1].devices.push(moved);
        for cached in [None, Some(101)] {
            status.ports[0].ecid = cached;
            assert!(check_targets(&status, &usb, &[selected]).is_err());
        }
        usb.ports[1].devices.clear();
        assert!(check_targets(&status, &usb, &[selected]).is_ok());
    }

    #[test]
    fn restore_rejects_a_target_that_is_not_the_selected_device() {
        let usb = crate::dfu::tests::snapshot();
        let mut status = restorable_port();
        status.ports[0].generation = 7;
        status.ports[0].ecid = Some(42);
        let selected = Target {
            port: Port::ALL[0],
            generation: 7,
            ecid: Some(42),
        };
        assert!(check_targets(&status, &usb, &[selected]).is_ok());
        status.ports[0].ecid = Some(43);
        assert!(check_targets(&status, &usb, &[selected]).is_err());
        // A client can select a restarting device before the new generation learns its ECID.
        status.ports[0].ecid = None;
        assert!(check_targets(&status, &usb, &[selected]).is_ok());
        status.ports[0].generation = 8;
        assert!(check_targets(&status, &usb, &[selected]).is_err());
        status.ports[0].generation = 7;
        let unidentified = Target {
            ecid: None,
            ..selected
        };
        assert!(check_targets(&status, &usb, &[unidentified]).is_ok());
        status.ports[0].generation = 8;
        assert!(check_targets(&status, &usb, &[unidentified]).is_err());
    }
}
