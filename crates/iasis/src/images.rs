//! IPSW cache and signed-release selection.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    ops::Deref,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use iasis_api::{CatalogModel, Fetch, Images, Offer, Release};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::TempPath;

use crate::{restore::PreparedIpsw, watch::Watch};

const CATALOG: &str = "https://api.ipsw.me";
const CATALOG_BYTES: u64 = 8 << 20;
const IMAGE_HOSTS: [&str; 3] = [
    "updates.cdn-apple.com",
    "secure-appldnld.apple.com",
    "appldnld.apple.com",
];
const LISTING: Duration = Duration::from_secs(600);
/// Unfinished uploads are discarded when the store opens.
const IMPORTING: &str = ".import-";
/// Detect files removed by the OS cache cleaner.
const CLEARED: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Firmware {
    pub version: String,
    pub build: String,
    pub url: String,
    pub sha256: Option<String>,
    pub bytes: u64,
}

fn is_sha256(sum: &str) -> bool {
    sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Firmware {
    /// Accept archive names only from Apple's download hosts.
    fn file_name(&self) -> Result<&str> {
        let rest = self
            .url
            .strip_prefix("https://")
            .context("image address is not HTTPS")?;
        let (host, path) = rest.split_once('/').context("image address has no path")?;
        ensure!(
            IMAGE_HOSTS.contains(&host),
            "The image URL points outside Apple's servers ({host})"
        );
        let name = path.rsplit('/').next().unwrap_or_default();
        ensure!(
            name.ends_with(".ipsw")
                && !name.starts_with('.')
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-,".contains(&b)),
            "image address has no usable file name"
        );
        Ok(name)
    }

    fn download_name(&self) -> Result<&str> {
        ensure!(
            self.sha256.as_deref().is_some_and(is_sha256),
            "the catalog lists no SHA-256 for build {}",
            self.build
        );
        self.file_name()
    }

    // Only downloadable records enter the queue or an image listing.
    fn id(&self) -> &str {
        self.sha256.as_deref().expect("validated download")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub identifier: String,
    pub name: String,
    pub hardware: Vec<(u32, u32)>,
}

impl Device {
    /// Only the download picker is limited to models with a USB restore image.
    fn supports_download(&self) -> bool {
        match self.identifier.as_str() {
            // The original iPhone's last IPSW predates BuildManifest.plist.
            "iPhone1,1" => false,
            id if id.starts_with("Watch") => false,
            // HomePod mini and the Apple TVs with a USB service port.
            id if id.starts_with("AudioAccessory") => {
                matches!(id, "AudioAccessory5,1" | "AudioAccessory11,1")
            }
            id if id.starts_with("AppleTV") => matches!(
                id,
                "AppleTV2,1" | "AppleTV3,1" | "AppleTV3,2" | "AppleTV5,3"
            ),
            _ => true,
        }
    }
}

pub trait Catalog: Send + Sync + 'static {
    fn devices(&self) -> Result<Vec<Device>>;
    /// The releases Apple signs for a model, newest first.
    fn releases(&self, identifier: &str) -> Result<Vec<Firmware>>;
    /// Write and verify the archive against its published SHA-256. A progress callback error
    /// cancels the download.
    fn fetch(
        &self,
        firmware: &Firmware,
        part: &Path,
        progress: &mut dyn FnMut(u64) -> Result<()>,
    ) -> Result<()>;
}

pub struct Network {
    listings: reqwest::blocking::Client,
    archives: reqwest::blocking::Client,
}

impl Network {
    pub fn new() -> Result<Self> {
        // Bound each read separately so a slow transfer can still finish.
        let client = |timeout| {
            reqwest::blocking::Client::builder()
                .user_agent(concat!("iasis/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(Duration::from_secs(20))
                .timeout(timeout)
                .build()
                .context("starting the image catalog's HTTP client")
        };
        Ok(Self {
            listings: client(Duration::from_secs(30))?,
            // Apply a stall timeout even when the archive takes hours to download.
            archives: client(Duration::from_secs(60))?,
        })
    }
}

#[derive(Deserialize)]
struct ListedBoard {
    cpid: u32,
    bdid: u32,
}

#[derive(Deserialize)]
struct ListedDevice {
    identifier: String,
    name: String,
    #[serde(default)]
    boards: Vec<ListedBoard>,
}

#[derive(Deserialize)]
struct ListedFirmware {
    version: String,
    buildid: String,
    url: String,
    sha256sum: Option<String>,
    filesize: u64,
    signed: bool,
}

#[derive(Deserialize)]
struct Listing {
    #[serde(default)]
    firmwares: Vec<ListedFirmware>,
}

impl Network {
    fn json<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T> {
        let response = self
            .listings
            .get(format!("{CATALOG}/{path}"))
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .context("contacting the image catalog")?;
        let mut text = String::new();
        response
            .take(CATALOG_BYTES + 1)
            .read_to_string(&mut text)
            .context("reading the image catalog")?;
        ensure!(
            text.len() as u64 <= CATALOG_BYTES,
            "the image catalog's answer is too large"
        );
        serde_json::from_str(&text).context("reading the image catalog's answer")
    }
}

/// Signing status also applies to local builds that lack a usable download.
fn signed(listing: Listing) -> Vec<Firmware> {
    listing
        .firmwares
        .into_iter()
        .filter(|listed| listed.signed)
        .map(|listed| Firmware {
            version: listed.version,
            build: listed.buildid,
            url: listed.url,
            sha256: listed
                .sha256sum
                .filter(|sum| is_sha256(sum))
                .map(|sum| sum.to_ascii_lowercase()),
            bytes: listed.filesize,
        })
        .collect()
}

fn downloadable(mut signed: Vec<Firmware>) -> Result<Vec<Firmware>> {
    // Never silently substitute an older download for the newest release.
    if let Some(newest) = signed.first() {
        newest.download_name()?;
    }
    signed.retain(|release| release.download_name().is_ok());
    Ok(signed)
}

impl Catalog for Network {
    fn devices(&self) -> Result<Vec<Device>> {
        let listed: Vec<ListedDevice> = self.json("v4/devices")?;
        Ok(listed
            .into_iter()
            .map(|device| Device {
                identifier: device.identifier,
                name: device.name,
                hardware: device
                    .boards
                    .iter()
                    .map(|board| (board.cpid, board.bdid))
                    .collect(),
            })
            .collect())
    }

    fn releases(&self, identifier: &str) -> Result<Vec<Firmware>> {
        ensure!(
            identifier
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b','),
            "invalid model identifier"
        );
        Ok(signed(self.json(&format!("v4/ipsw/device/{identifier}"))?))
    }

    fn fetch(
        &self,
        firmware: &Firmware,
        part: &Path,
        progress: &mut dyn FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(part)
            .context("opening the partial image")?;
        let mut buffer = vec![0; 1 << 20];
        let mut digest = Sha256::new();
        let mut have = 0;
        // Resume a partial download at the last byte written.
        let kept = file.metadata()?.len();
        if kept > firmware.bytes {
            file.set_len(0)?;
        } else {
            while have < kept {
                let count = file.read(&mut buffer)?;
                ensure!(count != 0, "partial image ended early");
                digest.update(&buffer[..count]);
                have += count as u64;
                progress(have)?;
            }
        }
        if have < firmware.bytes {
            let mut response = self
                .archives
                .get(&firmware.url)
                .header(reqwest::header::RANGE, format!("bytes={have}-"))
                .send()
                .context("requesting the image download")?;
            match response.status().as_u16() {
                206 => {}
                200 => {
                    file.set_len(0)?;
                    file.seek(SeekFrom::Start(0))?;
                    digest = Sha256::new();
                    have = 0;
                }
                status => bail!("The image server returned HTTP {status}"),
            }
            loop {
                let count = response.read(&mut buffer).context("receiving the image")?;
                if count == 0 {
                    break;
                }
                have += count as u64;
                ensure!(have <= firmware.bytes, "the image is larger than listed");
                file.write_all(&buffer[..count])
                    .context("writing the image")?;
                digest.update(&buffer[..count]);
                progress(have)?;
            }
        }
        ensure!(
            have == firmware.bytes,
            "The download ended after {have} of {} bytes",
            firmware.bytes
        );
        file.sync_all()?;
        let digest = digest.finalize();
        let sum: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        if firmware.sha256.as_deref() != Some(sum.as_str()) {
            drop(file);
            fs::remove_file(part).ok();
            bail!("the image does not match its published SHA-256");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Image {
    pub name: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(flatten)]
    pub ipsw: PreparedIpsw,
}

fn legacy_digest(name: &str) -> Option<&str> {
    name.strip_suffix(".ipsw")
        .filter(|digest| is_sha256(digest))
}

fn digest(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn remove_file(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("removing {}", path.display())),
    }
}

fn cleanup(path: &Path) {
    if let Err(error) = remove_file(path) {
        log::warn!("{error:#}");
    }
}

fn partial(cache: &Path, id: &str) -> PathBuf {
    cache.join(format!("{id}.ipsw.part"))
}

fn available_path(cache: &Path, name: &str, id: &str) -> PathBuf {
    let path = cache.join(name);
    if !path.exists() {
        return path;
    }
    let stem = Path::new(name).file_stem().unwrap().to_string_lossy();
    cache.join(format!("{stem}-{}.ipsw", &id[..12]))
}

impl Inner {
    // Older imports have a verified manifest but no digest. Hash them
    // once on this worker so a large cache cannot delay agent startup.
    fn upgrade_imports(&self) {
        let paths: Vec<_> = self
            .lock()
            .saved
            .images
            .iter()
            .filter(|i| i.sha256.is_empty())
            .map(|i| i.ipsw.path().to_owned())
            .collect();
        for path in paths {
            let sum = match digest(&path) {
                Ok(sum) => sum,
                Err(error) => {
                    log::warn!("Checking {}: {error:#}", path.display());
                    continue;
                }
            };
            let mut state = self.lock();
            if let Some(image) = state
                .saved
                .images
                .iter_mut()
                .find(|i| i.ipsw.path() == path)
                && image.ipsw.check_unchanged().is_ok()
            {
                image.sha256 = sum.clone();
                self.discard_download(&mut state, &sum);
                self.save(&state);
            }
        }
    }

    // A signed listing gives us Apple's filename for older checksum-named
    // downloads. Wait for a normal lookup rather than fetching a migration catalog.
    fn restore_names(&self, files: &[Firmware]) {
        let mut state = self.lock();
        for file in files {
            let (Some(id), Ok(name)) = (file.sha256.as_deref(), file.file_name()) else {
                continue;
            };
            if state.leased.contains_key(id) {
                continue;
            }
            let Some(image) = state
                .saved
                .images
                .iter_mut()
                .find(|i| i.sha256 == id && legacy_digest(&i.name).is_some())
            else {
                continue;
            };
            let path = available_path(&self.cache, name, id);
            let old = image.ipsw.path();
            if image.ipsw.check_unchanged().is_err() || fs::hard_link(old, &path).is_err() {
                continue;
            }
            if fs::remove_file(old).is_err() {
                fs::remove_file(&path).ok();
                continue;
            }
            image.name = path.file_name().unwrap().to_string_lossy().into_owned();
            image.ipsw.place(path.clone());
            if let Err(err) = image.ipsw.record_move(&path) {
                log::warn!("Checking renamed image: {err:#}");
            }
            self.save(&state);
        }
    }
}

fn is_archive_name(name: &str) -> bool {
    !name.starts_with('.')
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
        && Path::new(name).file_name() == Some(name.as_ref())
        && name.to_ascii_lowercase().ends_with(".ipsw")
}

impl Image {
    fn id(&self) -> &str {
        &self.sha256
    }

    fn covers(&self, identifier: &str) -> bool {
        self.ipsw
            .product_types
            .iter()
            .any(|kind| kind == identifier)
    }

    /// A build number alone cannot identify an IPSW. Distinct hardware families can share it.
    fn is(&self, identifier: &str, firmware: &Firmware) -> bool {
        self.sha256 == firmware.id() && self.covers(identifier)
    }

    fn describe(&self, os: &str) -> Release {
        Release {
            os: os.into(),
            version: self.ipsw.product_version.clone(),
            build: self.ipsw.build_version.clone(),
            bytes: self.ipsw.bytes(),
            image: Some(self.id().into()),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Download {
    identifier: String,
    /// Waiters and the worker share this allocation for the lifetime of one request.
    #[serde(
        serialize_with = "Firmware::serialize",
        deserialize_with = "shared_firmware"
    )]
    firmware: Arc<Firmware>,
    /// Keep the error visible until the next request retries the download.
    #[serde(skip)]
    error: Option<String>,
    /// Cancel when the last restore stops waiting, unless the user explicitly requested this
    /// download.
    #[serde(skip)]
    waiting: usize,
    #[serde(skip)]
    asked: bool,
}

fn shared_firmware<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Arc<Firmware>, D::Error> {
    Firmware::deserialize(d).map(Arc::new)
}

/// Which release a job installs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    /// The newest stored image, or Apple's newest signed release when none is stored or
    /// `latest` asks for it.
    Newest { latest: bool },
    /// The build the operator confirmed, from the store or downloaded.
    Build(String),
}

enum Pick {
    Held(Lease),
    Fetch(Wanted),
}

#[derive(Clone)]
struct Wanted {
    device: Device,
    firmware: Firmware,
    chip: u32,
    board: u32,
}

impl Wanted {
    fn id(&self) -> String {
        self.firmware.id().into()
    }
}

enum Poll {
    Ready(Lease),
    Coming(Option<Fetch>),
}

/// Finder stores its own IPSW downloads under `~/Library/iTunes`.
fn apple_copy(name: &str, bytes: u64) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    let folders: Vec<PathBuf> = std::env::home_dir()
        .and_then(|home| fs::read_dir(home.join("Library/iTunes")).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|folder| folder.to_string_lossy().ends_with(" Software Updates"))
        })
        .collect();
    #[cfg(not(target_os = "macos"))]
    let folders: Vec<PathBuf> = Vec::new();
    folders
        .into_iter()
        .map(|folder| folder.join(name))
        .find(|path| fs::metadata(path).is_ok_and(|file| file.is_file() && file.len() == bytes))
}

pub(crate) fn system(product_type: &str) -> Option<&'static str> {
    let families = [
        ("iPhone", "iOS"),
        ("iPad", "iPadOS"),
        ("AppleTV", "tvOS"),
        ("Watch", "watchOS"),
        ("AudioAccessory", "HomePod Software"),
        ("RealityDevice", "visionOS"),
    ];
    families
        .iter()
        .find(|(prefix, _)| product_type.starts_with(prefix))
        .map(|&(_, name)| name)
        .or_else(|| {
            (product_type.starts_with("Mac") || product_type.starts_with("iMac")).then_some("macOS")
        })
}

fn catalog_model(devices: &[Device], identifier: &str) -> CatalogModel {
    let device = devices.iter().find(|d| d.identifier == identifier);
    let name = device.map_or(identifier, |d| &d.name);
    CatalogModel {
        ambiguous: devices
            .iter()
            .any(|d| d.name == name && d.identifier != identifier),
        kind: crate::view::apple_kind(Some(name), Some(identifier)),
        name: name.replace("WiFi", "Wi-Fi"),
        identifier: identifier.into(),
    }
}

fn model_details(devices: &[Device], ids: &[String]) -> (Vec<CatalogModel>, Option<String>) {
    let mut details: Vec<_> = ids
        .iter()
        .filter(|id| system(id).is_some())
        .map(|id| catalog_model(devices, id))
        .collect();
    details.sort_by(|a, b| (&a.name, &a.identifier).cmp(&(&b.name, &b.identifier)));
    let names: BTreeSet<_> = details.iter().map(|d| d.name.clone()).collect();
    let mut names: Vec<_> = names.into_iter().collect();
    // Only collapse connectivity when both editions use this file.
    if names.len() == 2
        && let Some(wifi) = names.iter().find(|name| name.contains("Wi-Fi"))
        && names.contains(&wifi.replace("Wi-Fi", "Cellular"))
    {
        names = vec![
            wifi.replace("Wi-Fi, ", "")
                .replace(", Wi-Fi", "")
                .replace(" (Wi-Fi)", ""),
        ];
    }
    let mac = ids.iter().any(|id| system(id) == Some("macOS"));
    let summary = match names.as_slice() {
        [] => None,
        [one] => Some(one.clone()),
        _ if mac => mac_summary(&names),
        [a, b] => Some(format!("{a} and {b}")),
        [first, ..] => Some(format!("{first} and {} more", names.len() - 1)),
    };
    (details, summary)
}

// A narrow Mac release often lists every screen size for one or two chips.
// For broad releases, leave the full list in Get Info.
fn mac_summary(names: &[String]) -> Option<String> {
    if names.len() > 4 {
        return None;
    }
    let mut models = BTreeSet::new();
    for name in names {
        let (family, specs) = name.split_once(" (")?;
        let chip = specs.trim_end_matches(')').split(", ").find(|part| {
            part.starts_with('M') && part.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
        })?;
        models.insert((family, chip));
    }
    let mut pairs = models.into_iter();
    let (a, x) = pairs.next()?;
    let Some((b, y)) = pairs.next() else {
        return Some(format!("{a} ({x})"));
    };
    if pairs.next().is_some() {
        None
    } else if a == b {
        Some(format!("{a} ({x} and {y})"))
    } else if x == y {
        Some(format!("{a} and {b} ({x})"))
    } else {
        Some(format!("{a} ({x}) and {b} ({y})"))
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    images: Vec<Image>,
    devices: Vec<Device>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    downloads: Vec<Download>,
}

#[derive(Default)]
struct State {
    saved: Saved,
    fetch: Option<Fetch>,
    leased: BTreeMap<String, usize>,
    /// Delete after the last reader releases the archive.
    removing: BTreeSet<String>,
    listings: BTreeMap<String, (Instant, Vec<Firmware>)>,
    /// Ends the worker when the last `Store` handle drops.
    stop: bool,
}

struct Survey<'a> {
    /// Matching local images, newest first, excluding superseded builds.
    held: Vec<&'a Image>,
    lapsed: Vec<&'a Image>,
}

impl State {
    /// One archive can serve several product families. Only use its family as a fallback
    /// when all supported products agree.
    fn target_system(&self, chip: u32, board: u32, image: &PreparedIpsw) -> &'static str {
        self.saved
            .devices
            .iter()
            .find(|device| device.hardware.contains(&(chip, board)))
            .and_then(|device| system(&device.identifier))
            .or_else(|| {
                let model =
                    restorekit::device::lookup(chip.try_into().ok()?, board.try_into().ok()?)?;
                system(model.identifier)
            })
            .or_else(|| image.system())
            .unwrap_or("OS")
    }

    /// An import can satisfy an active, queued or failed download.
    fn clear_download(&mut self, id: &str) {
        self.saved.downloads.retain(|d| d.firmware.id() != id);
        if self.fetch.as_ref().is_some_and(|fetch| fetch.id == id) {
            self.fetch = None;
        }
    }

    fn images(&self) -> impl Iterator<Item = &Image> {
        self.saved.images.iter().filter(|image| {
            !image.sha256.is_empty()
                && !self.removing.contains(image.id())
                && image.ipsw.check_metadata().is_ok()
        })
    }

    fn stored(&self, id: &str) -> Option<&Image> {
        self.saved.images.iter().find(|image| image.id() == id)
    }

    fn require_idle(&self, id: &str) -> Result<()> {
        ensure!(
            !self.leased.contains_key(id),
            "A restore is using this image"
        );
        Ok(())
    }

    /// A new request can reclaim a leased image marked for deletion.
    fn keep(&mut self, identifier: &str, firmware: &Firmware) -> bool {
        let held = self
            .stored(firmware.id())
            .is_some_and(|image| image.covers(identifier) && image.ipsw.check_unchanged().is_ok());
        if held {
            self.removing.remove(firmware.id());
        }
        held
    }

    fn drop_files(&mut self, id: &str) -> Result<()> {
        while let Some(index) = self.saved.images.iter().position(|image| image.id() == id) {
            remove_file(self.saved.images[index].ipsw.path())?;
            self.saved.images.remove(index);
        }
        Ok(())
    }

    fn next(&self) -> Option<&Download> {
        self.saved
            .downloads
            .iter()
            .find(|download| download.error.is_none())
    }

    fn queued(&self, id: &str) -> bool {
        self.saved.downloads.iter().any(|d| d.firmware.id() == id)
    }

    fn active_download(&self, firmware: &Arc<Firmware>) -> Option<usize> {
        if self.stop {
            return None;
        }
        self.saved.downloads.iter().position(|download| {
            Arc::ptr_eq(&download.firmware, firmware) && download.error.is_none()
        })
    }

    /// An unlisted build can be a beta ahead of the public catalog.
    fn survey(&self, chip: u32, board: u32, signed: Option<&[Firmware]>) -> Survey<'_> {
        let fits = self.images().filter(|image| image.ipsw.erases(chip, board));
        let signed = signed.unwrap_or_default();
        let newest = signed
            .iter()
            .filter_map(|release| crate::restore::version_components(&release.version))
            .max();
        let (lapsed, mut held): (Vec<_>, Vec<_>) = fits.partition(|image| {
            !signed
                .iter()
                .any(|release| release.build == image.ipsw.build_version)
                && crate::restore::version_components(&image.ipsw.product_version)
                    .zip(newest.as_ref())
                    .is_some_and(|(local, listed)| listed >= &local)
        });
        held.sort_by(|a, b| b.ipsw.release().cmp(&a.ipsw.release()));
        Survey { held, lapsed }
    }
}

struct Inner {
    cache: PathBuf,
    catalog: Box<dyn Catalog>,
    state: Mutex<State>,
    changed: Condvar,
    changes: Arc<Watch>,
    /// Serialise refreshes for an uncached model.
    devices_asked: Mutex<Option<Instant>>,
    _lock: File,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// A failed read says nothing about the integrity of the archive.
    fn adopt(&self) {
        let Ok(entries) = fs::read_dir(&self.cache) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if !is_archive_name(name) || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                continue;
            }
            let listed = self.lock().saved.images.iter().any(|i| i.name == name);
            if listed {
                continue;
            }
            log::info!("Checking unindexed image {}", path.display());
            let verify = || -> Result<Image> {
                let sha256 = digest(&path)?;
                if let Some(sum) = legacy_digest(name) {
                    ensure!(
                        sha256.eq_ignore_ascii_case(sum),
                        "the stored SHA-256 differs"
                    );
                }
                Ok(Image {
                    name: name.to_owned(),
                    sha256,
                    ipsw: PreparedIpsw::open(&path)?,
                })
            };
            match verify() {
                Ok(image) => {
                    let mut state = self.lock();
                    self.discard_download(&mut state, image.id());
                    if state.stored(image.id()).is_none() {
                        state.saved.images.push(image);
                    }
                    self.save(&state);
                }
                Err(error) if error.chain().any(|cause| cause.is::<io::Error>()) => {
                    log::warn!("Reading {}: {error:#}", path.display());
                }
                Err(error) => {
                    log::warn!("Removing invalid image {} ({error:#})", path.display());
                    cleanup(&path);
                }
            }
        }
    }

    fn write_index(&self, state: &State) -> Result<()> {
        fs::create_dir_all(&self.cache)?;
        let temporary = self.cache.join("index.json.new");
        fs::write(&temporary, serde_json::to_vec_pretty(&state.saved)?)?;
        fs::rename(temporary, self.cache.join("index.json"))?;
        Ok(())
    }

    fn save(&self, state: &State) {
        if let Err(error) = self.write_index(state) {
            log::error!("Saving the index: {error:#}");
        }
        self.changes.changed();
    }

    // Coalesce startup, the picker and lookups for unknown chip IDs. Known
    // models stay usable while a refresh is in flight.
    fn refresh_devices(&self) -> Result<Vec<Device>> {
        let mut asked = self.devices_asked.lock().unwrap();
        if asked.is_some_and(|at| at.elapsed() < LISTING) {
            let state = self.lock();
            if !state.saved.devices.is_empty() {
                return Ok(state.saved.devices.clone());
            }
        }
        *asked = Some(Instant::now());
        let mut devices = self.catalog.devices()?;
        devices.retain(|device| system(&device.identifier).is_some());
        let mut state = self.lock();
        state.saved.devices.clone_from(&devices);
        self.save(&state);
        Ok(devices)
    }

    /// Reconcile the index with files evicted by the OS. Return whether the index changed.
    fn forget_cleared(&self, state: &mut State) -> bool {
        let held = state.saved.images.len();
        state.saved.images.retain(|image| {
            // A running worker may open the archive again. Reserve its filename
            // until the last lease ends, even if the OS evicted the file.
            let missing = !state.leased.contains_key(image.id())
                && matches!(image.ipsw.path().try_exists(), Ok(false));
            if missing {
                log::info!("Image no longer on disk: {}", image.ipsw.path().display());
            }
            !missing
        });
        state.saved.images.len() != held
    }

    /// Process one download at a time and reconcile the cache between jobs.
    fn work(&self) {
        self.upgrade_imports();
        self.adopt();
        let _ = self.refresh_devices();
        loop {
            let next = {
                let state = self.lock();
                let (mut state, _) = self
                    .changed
                    .wait_timeout_while(state, CLEARED, |state| {
                        !state.stop && state.next().is_none()
                    })
                    .unwrap();
                if state.stop {
                    return;
                }
                if self.forget_cleared(&mut state) {
                    self.save(&state);
                }
                state
                    .next()
                    .map(|download| (download.firmware.clone(), download.identifier.clone()))
            };
            let Some((firmware, model)) = next else {
                continue;
            };
            let staged = self.fetch(&firmware, &model);
            let mut state = self.lock();
            state.fetch = None;
            if staged.is_err() && !state.queued(firmware.id()) {
                cleanup(&partial(&self.cache, firmware.id()));
            }
            if let Some(index) = state.active_download(&firmware)
                && let Err(error) = staged.and_then(|staged| self.publish(&mut state, staged))
            {
                log::warn!(
                    "{} ({}) did not download: {error:#}",
                    firmware.version,
                    firmware.build
                );
                state.saved.downloads[index].error = Some(format!("{error:#}"));
            }
            self.save(&state);
        }
    }

    fn discard_download(&self, state: &mut State, id: &str) {
        // The worker cleans up its own open file when it observes the cancellation.
        if !state.fetch.as_ref().is_some_and(|fetch| fetch.id == id) {
            cleanup(&partial(&self.cache, id));
        }
        state.clear_download(id);
    }

    fn publish(&self, state: &mut State, staged: Staged) -> Result<PreparedIpsw> {
        let Staged {
            part,
            id,
            name,
            mut ipsw,
        } = staged;
        self.forget_cleared(state);
        let path = if let Some(existing) = state.stored(&id) {
            match existing.ipsw.check_unchanged() {
                Ok(()) => {
                    let ipsw = existing.ipsw.clone();
                    self.discard_download(state, &id);
                    state.removing.remove(&id);
                    return Ok(ipsw);
                }
                Err(error) => {
                    state.require_idle(&id)?;
                    if error.is::<io::Error>() {
                        return Err(error);
                    }
                }
            }
            let path = existing.ipsw.path().to_owned();
            part.persist(&path)
                .map_err(|error| error.error)
                .with_context(|| format!("replacing {}", path.display()))?;
            path
        } else {
            let path = available_path(&self.cache, &name, &id);
            ensure!(
                !state
                    .saved
                    .images
                    .iter()
                    .any(|image| image.ipsw.path() == path),
                "A restore is using this file name"
            );
            part.persist_noclobber(&path)
                .map_err(|error| error.error)
                .with_context(|| format!("saving {} in the store", path.display()))?;
            path
        };
        ipsw.record_move(&path)?;
        self.discard_download(state, &id);
        state.removing.remove(&id);
        state.saved.images.retain(|image| image.id() != id);
        state.saved.images.push(Image {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            sha256: id,
            ipsw: ipsw.clone(),
        });
        Ok(ipsw)
    }

    fn fetch(&self, firmware: &Arc<Firmware>, model: &str) -> Result<Staged> {
        let name = firmware.download_name()?;
        let id = firmware.id().to_owned();
        fs::create_dir_all(&self.cache)?;
        let part = partial(&self.cache, &id);
        let fetch = Fetch {
            id: id.clone(),
            version: firmware.version.clone(),
            build: firmware.build.clone(),
            bytes: firmware.bytes,
            done: 0,
            estimated_completion_at: None,
        };
        {
            let mut state = self.lock();
            ensure!(
                state.active_download(firmware).is_some(),
                "The image download was cancelled"
            );
            state.require_idle(&id)?;
            self.write_index(&state)
                .context("saving the image download")?;
            state.fetch = Some(fetch.clone());
        }
        self.changes.changed();
        log::info!(
            "Fetching {} ({}), {:.1}GB",
            firmware.version,
            firmware.build,
            firmware.bytes as f64 / 1e9
        );
        let mut reported = Instant::now();
        // Measure only bytes transferred on this attempt.
        let mut since: Option<(Instant, u64)> = None;
        let mut progress = |done: u64| {
            if reported.elapsed() < Duration::from_millis(250) {
                return Ok(());
            }
            reported = Instant::now();
            if since.is_none_or(|(_, from)| done < from) {
                since = Some((reported, done));
            }
            let (start, from) = since.unwrap_or((reported, done));
            let mut state = self.lock();
            ensure!(
                state.active_download(firmware).is_some(),
                "The image download was cancelled"
            );
            state.fetch = Some(Fetch {
                done,
                estimated_completion_at: finish(
                    start.elapsed(),
                    done - from,
                    firmware.bytes.saturating_sub(done),
                ),
                ..fetch.clone()
            });
            drop(state);
            self.changes.changed();
            Ok(())
        };
        // A filesystem clone of Finder's download still needs the catalog checksum.
        let copied = apple_copy(name, firmware.bytes).filter(|copy| {
            log::info!("Copying {}", copy.display());
            fs::copy(copy, &part)
                .inspect_err(|error| log::warn!("Copying {}: {error}", copy.display()))
                .is_ok()
        });
        let mut fetched = self.catalog.fetch(firmware, &part, &mut progress);
        if let (Some(copy), Err(error)) = (&copied, &fetched)
            && self.lock().active_download(firmware).is_some()
        {
            log::warn!("{}: {error:#}", copy.display());
            fs::remove_file(&part).ok();
            fetched = self.catalog.fetch(firmware, &part, &mut progress);
        }
        fetched?;
        let part = TempPath::try_from_path(part)?;
        let ipsw = PreparedIpsw::open_checksummed(&part)?;
        ensure!(
            ipsw.build_version == firmware.build,
            "the archive is build {}, not the {} listed",
            ipsw.build_version,
            firmware.build
        );
        ensure!(
            ipsw.product_types.iter().any(|kind| kind == model),
            "the archive does not support {model}"
        );
        Ok(Staged {
            part,
            id,
            name: name.into(),
            ipsw,
        })
    }
}

/// When a download moving `moved` bytes in `elapsed` will finish the `left` bytes at that rate.
/// The first seconds include connection setup, so they don't give a rate.
fn finish(elapsed: Duration, moved: u64, left: u64) -> Option<chrono::DateTime<chrono::Utc>> {
    if elapsed < Duration::from_secs(3) || moved == 0 {
        return None;
    }
    let seconds = left as f64 * elapsed.as_secs_f64() / moved as f64;
    Some(chrono::Utc::now() + Duration::from_secs_f64(seconds))
}

struct Staged {
    name: String,
    part: TempPath,
    id: String,
    ipsw: PreparedIpsw,
}

/// Keep the IPSW available until the restore drops its lease.
pub struct Lease {
    pub(crate) os: &'static str,
    id: String,
    inner: Arc<Inner>,
    image: PreparedIpsw,
}

impl std::ops::Deref for Lease {
    type Target = PreparedIpsw;
    fn deref(&self) -> &PreparedIpsw {
        &self.image
    }
}

impl std::fmt::Debug for Lease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.image.fmt(f)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let id = self.id.as_str();
        let mut state = self.inner.lock();
        if let Some(count) = state.leased.get_mut(id) {
            *count -= 1;
            if *count == 0 {
                state.leased.remove(id);
                if state.removing.remove(id) {
                    if let Err(error) = state.drop_files(id) {
                        log::warn!("{error:#}");
                    }
                    self.inner.save(&state);
                }
            }
        }
    }
}

/// Dropping the last waiter cancels downloads requested only by restores.
struct Interest {
    inner: Arc<Inner>,
    firmware: Arc<Firmware>,
}

impl Drop for Interest {
    fn drop(&mut self) {
        let mut state = self.inner.lock();
        let firmware = &self.firmware;
        if let Some(download) = state
            .saved
            .downloads
            .iter_mut()
            .find(|download| Arc::ptr_eq(&download.firmware, firmware))
        {
            download.waiting -= 1;
            // Keep failed downloads visible until explicitly retried.
            if download.waiting == 0 && !download.asked && download.error.is_none() {
                self.inner.discard_download(&mut state, firmware.id());
                self.inner.changed.notify_all();
            }
            drop(state);
            self.inner.changes.changed();
        }
    }
}

/// Stops the worker when the last `Store` clone drops, which releases the cache lock.
struct Handle {
    inner: Arc<Inner>,
}

impl Deref for Handle {
    type Target = Inner;

    fn deref(&self) -> &Inner {
        &self.inner
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stop = true;
        self.inner.changed.notify_all();
    }
}

#[derive(Clone)]
pub struct Store(Arc<Handle>);

impl Store {
    /// Open the image cache for exclusive use.
    pub fn open(
        cache: impl Into<PathBuf>,
        state_dir: impl AsRef<Path>,
        catalog: impl Catalog,
        changes: Arc<Watch>,
    ) -> Result<Self> {
        let cache = std::path::absolute(cache.into())?;
        // The lock must survive eviction of the cache directory.
        fs::create_dir_all(state_dir.as_ref())?;
        let lock = File::create(state_dir.as_ref().join("images.lock"))?;
        lock.try_lock()
            .ok()
            .context("another Iasis process holds the image store")?;
        fs::create_dir_all(&cache).context("creating the image cache")?;
        // Imports have no remote source. A partial download keyed by its
        // expected checksum can be resumed after the agent restarts.
        for entry in fs::read_dir(&cache)?.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(IMPORTING)
                || name
                    .strip_suffix(".part")
                    .is_some_and(|base| legacy_digest(base).is_none())
            {
                fs::remove_file(entry.path()).ok();
            }
        }
        // Rebuild an unreadable index from cached archives.
        let index = cache.join("index.json");
        let mut saved: Saved = match fs::read(&index) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                log::warn!(
                    "Rebuilding image index {} after a read error ({error})",
                    index.display()
                );
                Saved::default()
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Saved::default(),
            Err(error) => {
                return Err(error).with_context(|| format!("reading {}", index.display()));
            }
        };
        saved
            .devices
            .retain(|device| system(&device.identifier).is_some());
        let listed = saved.images.len();
        let mut upgraded = false;
        saved.images.retain(|image| is_archive_name(&image.name));
        for image in &mut saved.images {
            image.ipsw.place(cache.join(&image.name));
        }
        // Revalidate archives modified outside the store.
        saved
            .images
            .retain(|image| match image.ipsw.check_unchanged() {
                Ok(()) => true,
                Err(error) => {
                    log::warn!("{}: {error:#}", image.ipsw.path().display());
                    false
                }
            });
        for image in &mut saved.images {
            if image.sha256.is_empty()
                && let Some(hash) = legacy_digest(&image.name)
            {
                image.sha256 = hash.to_ascii_lowercase();
                upgraded = true;
            }
        }
        // Keep only identifiable partials. Resuming requires an explicit request.
        let queued = saved.downloads.len();
        saved.downloads.retain_mut(|download| {
            let firmware = &download.firmware;
            if firmware.download_name().is_err() || system(&download.identifier).is_none() {
                return false;
            }
            let path = partial(&cache, firmware.id());
            if saved.images.iter().any(|image| image.id() == firmware.id()) {
                cleanup(&path);
                return false;
            }
            download.error = Some("The download was interrupted.".into());
            path.is_file()
        });
        let index_changed =
            upgraded || saved.images.len() != listed || saved.downloads.len() != queued;
        let inner = Arc::new(Inner {
            cache,
            catalog: Box::new(catalog),
            state: Mutex::new(State {
                saved,
                ..State::default()
            }),
            changed: Condvar::new(),
            changes,
            devices_asked: Mutex::default(),
            _lock: lock,
        });
        let store = Self(Arc::new(Handle {
            inner: inner.clone(),
        }));
        if index_changed {
            store.0.save(&store.0.lock());
        }
        thread::Builder::new()
            .name("images".into())
            .spawn(move || inner.work())?;
        Ok(store)
    }

    pub fn snapshot(&self) -> Images {
        let state = self.0.lock();
        // The OS can evict cached files while the agent is running.
        let here = state.images();
        let held = here.map(|image| {
            let (models, summary) = model_details(&state.saved.devices, &image.ipsw.product_types);
            let Release {
                os,
                version,
                build,
                bytes,
                ..
            } = image.describe(image.ipsw.system().unwrap_or("OS"));
            iasis_api::Image {
                id: image.id().into(),
                os,
                version,
                build,
                bytes,
                models,
                summary,
                ready: true,
                error: None,
                path: Some(image.ipsw.path().display().to_string()),
                in_use: state.leased.contains_key(image.id()),
            }
        });
        let coming = state
            .saved
            .downloads
            .iter()
            .map(|download| iasis_api::Image {
                id: download.firmware.id().into(),
                os: system(&download.identifier).unwrap_or_default().into(),
                version: download.firmware.version.clone(),
                build: download.firmware.build.clone(),
                bytes: download.firmware.bytes,
                models: Vec::new(),
                // The selected model distinguishes same-build downloads. Only the
                // completed archive tells us which other models it supports.
                summary: (system(&download.identifier) != Some("macOS")).then(|| {
                    let model = catalog_model(&state.saved.devices, &download.identifier);
                    if model.ambiguous {
                        format!("{} ({})", model.name, model.identifier)
                    } else {
                        model.name
                    }
                }),
                ready: false,
                error: download.error.clone(),
                path: None,
                in_use: download.waiting > 0,
            });
        Images {
            error: None,
            images: held.chain(coming).collect(),
            fetch: state.fetch.clone(),
        }
    }

    pub(crate) fn device_name(
        &self,
        identifier: Option<&str>,
        hardware: Option<(u32, u32)>,
    ) -> Option<String> {
        if identifier.is_none() && hardware.is_none() {
            return None;
        }
        self.0
            .lock()
            .saved
            .devices
            .iter()
            .find(|device| {
                identifier == Some(device.identifier.as_str())
                    || hardware.is_some_and(|ids| device.hardware.contains(&ids))
            })
            .map(|device| device.name.clone())
    }

    pub fn catalog(&self) -> Result<Vec<CatalogModel>> {
        let mut devices = self.0.lock().saved.devices.clone();
        if devices.is_empty() {
            devices = self.0.refresh_devices()?;
        }
        devices.retain(Device::supports_download);
        Ok(devices
            .iter()
            .map(|d| catalog_model(&devices, &d.identifier))
            .collect())
    }

    fn device(&self, identifier: &str) -> Result<Device> {
        let known = |devices: &[Device]| {
            devices
                .iter()
                .find(|device| device.identifier.eq_ignore_ascii_case(identifier))
                .cloned()
        };
        let listed = known(&self.0.lock().saved.devices);
        match listed {
            Some(device) => Ok(device),
            None => known(&self.0.refresh_devices()?)
                .with_context(|| format!("The catalog has no entry for model {identifier}")),
        }
    }

    pub fn releases(&self, identifier: &str) -> Result<Vec<Release>> {
        let device = self.device(identifier)?;
        let os = system(&device.identifier).context("Unsupported model")?;
        Ok(downloadable(self.signed(&device.identifier)?)?
            .into_iter()
            .map(|firmware| Release {
                os: os.into(),
                version: firmware.version,
                build: firmware.build,
                bytes: firmware.bytes,
                image: firmware.sha256,
            })
            .collect())
    }

    /// Keep the same offers for a confirmed plan and its restore.
    fn signed(&self, identifier: &str) -> Result<Vec<Firmware>> {
        if let Some((listed, releases)) = self.0.lock().listings.get(identifier)
            && listed.elapsed() < LISTING
        {
            return Ok(releases.clone());
        }
        let releases = self.0.catalog.releases(identifier)?;
        self.0.restore_names(&releases);
        self.0
            .lock()
            .listings
            .insert(identifier.to_owned(), (Instant::now(), releases.clone()));
        Ok(releases)
    }

    pub fn download(&self, identifier: &str, build: Option<&str>) -> Result<()> {
        let device = self.device(identifier)?;
        let mut releases = self.signed(&device.identifier)?.into_iter();
        let firmware = match build {
            None => releases.next(),
            Some(build) => releases.find(|release| release.build.eq_ignore_ascii_case(build)),
        };
        let firmware = firmware.with_context(|| match build {
            Some(build) => format!("Apple isn't signing build {build} for {}", device.name),
            None => format!("Apple isn't signing a release for {}", device.name),
        })?;
        firmware.download_name()?;
        self.want(&device, firmware, true);
        Ok(())
    }

    /// Queue or retry a release. Explicit downloads survive cancellation of the jobs waiting
    /// for them.
    fn want(&self, device: &Device, firmware: Firmware, asked: bool) -> Option<Arc<Firmware>> {
        let mut state = self.0.lock();
        if state.keep(&device.identifier, &firmware) {
            drop(state);
            self.0.changes.changed();
            return None;
        }
        let waiting = usize::from(!asked);
        let download = match state
            .saved
            .downloads
            .iter_mut()
            .find(|download| download.firmware.id() == firmware.id())
        {
            Some(download) => {
                download.error = None;
                download.asked |= asked;
                download.waiting += waiting;
                download.firmware.clone()
            }
            None => {
                let firmware = Arc::new(firmware);
                state.saved.downloads.push(Download {
                    identifier: device.identifier.clone(),
                    firmware: firmware.clone(),
                    error: None,
                    waiting,
                    asked,
                });
                firmware
            }
        };
        drop(state);
        self.0.changed.notify_all();
        self.0.changes.changed();
        Some(download)
    }

    pub fn model_for(&self, chip: u32, board: u32) -> Result<Device> {
        let known = |devices: &[Device]| {
            devices
                .iter()
                .find(|device| device.hardware.contains(&(chip, board)))
                .cloned()
        };
        let unknown = || format!("no known model has CPID:{chip:04X} BDID:{board:02X}");
        if let Some(device) = known(&self.0.lock().saved.devices) {
            return Ok(device);
        }
        known(&self.0.refresh_devices()?).with_context(unknown)
    }

    /// An unlisted model can still use a matching local IPSW.
    fn listed(&self, chip: u32, board: u32) -> Result<(Device, Vec<Firmware>)> {
        let device = self.model_for(chip, board)?;
        let releases = self.signed(&device.identifier)?;
        Ok((device, releases))
    }

    pub fn offer(&self, chip: u32, board: u32) -> Offer {
        if let Some(reason) = crate::restore::restore_issue(chip) {
            return Offer {
                problem: Some(reason.into()),
                ..Offer::default()
            };
        }
        let listed = self.listed(chip, board);
        let signed = listed
            .as_ref()
            .ok()
            .map(|(_, releases)| releases.as_slice());
        let state = self.0.lock();
        let held = state.survey(chip, board, signed).held;
        let latest = listed.as_ref().ok().and_then(|(device, releases)| {
            let newest = releases.first()?;
            Some(Release {
                os: system(&device.identifier).unwrap_or_default().into(),
                version: newest.version.clone(),
                build: newest.build.clone(),
                bytes: newest.bytes,
                image: newest.sha256.clone(),
            })
        });
        let held = held
            .first()
            .map(|image| image.describe(state.target_system(chip, board, &image.ipsw)));
        Offer {
            // Preferring the latest takes Apple's newest signed release, as `pick` does.
            newer: matches!((&latest, &held), (Some(latest), Some(held)) if latest.build != held.build),
            latest,
            held,
            problem: listed.err().map(|error| format!("{error:#}")),
        }
    }

    /// Honor a confirmed build. Otherwise prefer a local image unless `latest`
    /// requests the latest signed release and the catalog is reachable.
    fn pick(&self, chip: u32, board: u32, choice: &Choice) -> Result<Pick> {
        if let Some(reason) = crate::restore::restore_issue(chip) {
            bail!(reason);
        }
        let listed = self.listed(chip, board);
        let mut state = self.0.lock();
        if self.0.forget_cleared(&mut state) {
            self.0.save(&state);
        }
        let signed = listed
            .as_ref()
            .ok()
            .map(|(_, releases)| releases.as_slice());
        let survey = state.survey(chip, board, signed);
        let held = survey
            .held
            .iter()
            .find(|image| match choice {
                Choice::Newest { .. } => true,
                Choice::Build(build) => image.ipsw.build_version == *build,
            })
            .map(|image| image.ipsw.clone());
        let lapsed: Vec<String> = survey
            .lapsed
            .iter()
            // A build can lose signing for one target and remain usable on another.
            .filter(|image| {
                image
                    .ipsw
                    .product_types
                    .iter()
                    .filter(|id| system(id).is_some())
                    .count()
                    == 1
            })
            .map(|image| image.id().to_owned())
            .collect();
        if !lapsed.is_empty() {
            for id in lapsed {
                if state.leased.contains_key(&id) {
                    state.removing.insert(id);
                } else if let Err(error) = state.drop_files(&id) {
                    log::warn!("{error:#}");
                }
            }
            self.0.save(&state);
        }
        let latest = matches!(choice, Choice::Newest { latest: true });
        let (device, releases) = match (listed, held) {
            (Ok(listed), None) => listed,
            (Ok(listed), Some(_)) if latest => listed,
            (Ok(_), Some(held)) => {
                return Ok(Pick::Held(self.lease(&mut state, held, chip, board)));
            }
            (Err(error), Some(held)) => {
                log::warn!("Using the image in the store: {error:#}");
                return Ok(Pick::Held(self.lease(&mut state, held, chip, board)));
            }
            (Err(error), None) => return Err(error),
        };
        let firmware = match choice {
            Choice::Newest { .. } => releases
                .into_iter()
                .next()
                .with_context(|| format!("Apple isn't signing a release for {}", device.name))?,
            Choice::Build(build) => releases
                .into_iter()
                .find(|release| release.build == *build)
                .with_context(|| format!("Apple no longer signs {build} for {}", device.name))?,
        };
        firmware.download_name()?;
        Ok(Pick::Fetch(Wanted {
            device,
            firmware,
            chip,
            board,
        }))
    }

    fn queue(&self, wanted: &Wanted) -> Option<Interest> {
        let firmware = self.want(&wanted.device, wanted.firmware.clone(), false)?;
        Some(Interest {
            inner: self.0.inner.clone(),
            firmware,
        })
    }

    /// Return the requested archive, its download progress or the error from its last
    /// attempt.
    fn poll(&self, wanted: &Wanted) -> Result<Poll> {
        let Wanted {
            device,
            firmware,
            chip,
            board,
        } = wanted;
        let mut state = self.0.lock();
        let here = state
            .images()
            .find(|image| image.is(&device.identifier, firmware));
        if let Some(image) = here {
            ensure!(
                image.ipsw.erases(*chip, *board),
                "The image for {} doesn't support this device",
                device.name
            );
            let image = image.ipsw.clone();
            return Ok(Poll::Ready(self.lease(&mut state, image, *chip, *board)));
        }
        let download = state
            .saved
            .downloads
            .iter()
            .find(|download| download.firmware.id() == firmware.id())
            .with_context(|| format!("The image download for {} was cancelled", device.name))?;
        if let Some(error) = &download.error {
            bail!("{}: {error}", device.name);
        }
        Ok(Poll::Coming(
            state
                .fetch
                .clone()
                .filter(|fetch| fetch.id == firmware.id()),
        ))
    }

    /// Wait for the chosen IPSW. The callback receives progress at least once a second and
    /// can cancel the wait.
    pub fn obtain(
        &self,
        chip: u32,
        board: u32,
        choice: &Choice,
        mut waiting: impl FnMut(&str, Option<&Fetch>) -> Result<()>,
    ) -> Result<Lease> {
        let mut seen = self.0.changes.count();
        let wanted = match self.pick(chip, board, choice)? {
            Pick::Held(ipsw) => return Ok(ipsw),
            Pick::Fetch(wanted) => wanted,
        };
        let _interest = self.queue(&wanted);
        loop {
            match self.poll(&wanted)? {
                Poll::Ready(ipsw) => return Ok(ipsw),
                Poll::Coming(fetch) => waiting(&wanted.id(), fetch.as_ref())?,
            }
            seen = self
                .0
                .changes
                .wait(seen, Some(Instant::now() + Duration::from_secs(1)));
        }
    }

    fn lease(&self, state: &mut State, image: PreparedIpsw, chip: u32, board: u32) -> Lease {
        let id = state
            .saved
            .images
            .iter()
            .find(|stored| stored.ipsw.path() == image.path())
            .unwrap()
            .id()
            .to_owned();
        *state.leased.entry(id.clone()).or_default() += 1;
        Lease {
            id,
            os: state.target_system(chip, board, &image),
            inner: self.0.inner.clone(),
            image,
        }
    }

    /// Publish an imported IPSW only after all members pass checksum verification.
    pub fn import(&self, name: &str, source: &mut dyn Read, bytes: u64) -> Result<PreparedIpsw> {
        ensure!(is_archive_name(name), "{name:?} is not an IPSW file name");
        fs::create_dir_all(&self.0.cache)?;
        let mut part = tempfile::Builder::new()
            .prefix(IMPORTING)
            .tempfile_in(&self.0.cache)
            .context("creating the image file")?;
        let mut digest = Sha256::new();
        let mut buffer = vec![0; 1 << 20];
        let mut source = source.take(bytes);
        let mut received = 0;
        loop {
            let count = source.read(&mut buffer).context("receiving the archive")?;
            if count == 0 {
                break;
            }
            part.write_all(&buffer[..count])?;
            digest.update(&buffer[..count]);
            received += count as u64;
        }
        ensure!(
            received == bytes,
            "the archive ended after {received} of {bytes} bytes"
        );
        part.as_file().sync_all()?;
        let ipsw = PreparedIpsw::open(part.path())?;
        ensure!(
            ipsw.systems().next().is_some(),
            "This IPSW doesn't install an operating system that Iasis supports."
        );
        let id = format!("{:x}", digest.finalize());
        let name = match legacy_digest(name) {
            Some(hash) if !hash.eq_ignore_ascii_case(&id) => format!("Imported-{name}"),
            _ => name.to_owned(),
        };
        let staged = Staged {
            part: part.into_temp_path(),
            id,
            name,
            ipsw,
        };
        let mut state = self.0.lock();
        let ipsw = self.0.publish(&mut state, staged)?;
        self.0.save(&state);
        Ok(ipsw)
    }

    pub fn cancel_download(&self, id: &str) -> Result<()> {
        let mut state = self.0.lock();
        let download = state
            .saved
            .downloads
            .iter()
            .find(|d| d.firmware.id() == id)
            .context("This download is no longer pending")?;
        ensure!(download.waiting == 0, "A restore needs this download");
        if !state.fetch.as_ref().is_some_and(|fetch| fetch.id == id) {
            remove_file(&partial(&self.0.cache, id))?;
        }
        state.clear_download(id);
        self.0.save(&state);
        Ok(())
    }

    pub fn retry_download(&self, id: &str) -> Result<()> {
        let mut state = self.0.lock();
        let download = state
            .saved
            .downloads
            .iter_mut()
            .find(|d| d.firmware.id() == id && d.error.is_some())
            .context("This download is no longer awaiting a retry")?;
        ensure!(download.waiting == 0, "A restore needs this download");
        download.asked = true;
        download.error = None;
        drop(state);
        self.0.changed.notify_all();
        self.0.changes.changed();
        Ok(())
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let mut state = self.0.lock();
        ensure!(state.stored(id).is_some(), "the store has no image {id}");
        state.require_idle(id)?;
        state.drop_files(id)?;
        self.0.save(&state);
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender},
    };
    use zip::{ZipWriter, write::SimpleFileOptions};

    fn open(root: &Path, catalog: impl Catalog) -> Result<Store> {
        Store::open(root.join("cache"), root, catalog, Arc::default())
    }

    fn import(store: &Store, path: &Path) -> Result<PreparedIpsw> {
        let mut file = File::open(path)?;
        let bytes = file.metadata()?.len();
        let name = path.file_name().unwrap().to_str().unwrap();
        store.import(name, &mut file, bytes)
    }

    /// Index writes may leave a temporary file while the worker is running.
    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| !["index.json", "index.json.new"].contains(&name.as_str()))
            .collect();
        names.sort();
        names
    }

    #[test]
    fn bridge_firmware_cannot_be_imported_or_selected_from_an_old_cache() {
        let temp = tempfile::tempdir().unwrap();
        let local = temp.path().join("Firmware.ipsw");
        archive(&local, "11.0", "24P6005", &["iBridge2,4"]);
        let cache = temp.path().join("cache");
        fs::create_dir_all(&cache).unwrap();
        fs::copy(&local, cache.join("Previous.ipsw")).unwrap();
        let store = open(temp.path(), Shelf::new()).unwrap();
        until("the store to index the old firmware", || {
            !store.snapshot().images.is_empty()
        });
        let offer = store.offer(0x8012, 12);
        assert!(offer.held.is_none() && offer.latest.is_none());
        assert!(format!("{:#}", import(&store, &local).unwrap_err()).contains("operating system"));
        for choice in [
            Choice::Newest { latest: false },
            Choice::Build("24P6005".into()),
        ] {
            let err = store.pick(0x8012, 0x0c, &choice).err().unwrap();
            assert_eq!(err.to_string(), offer.problem.as_deref().unwrap());
        }
        assert!(cache.join("Previous.ipsw").exists());
    }

    #[test]
    fn a_supported_image_can_also_contain_firmware() {
        let temp = tempfile::tempdir().unwrap();
        let store = open(temp.path(), Shelf::new()).unwrap();
        let local = temp.path().join("Mac.ipsw");
        archive(&local, "15.7", "24H241", &["iBridge2,4", "Macmini9,1"]);
        let ipsw = import(&store, &local).unwrap();
        assert!(ipsw.erases(0x8103, 34));
        assert!(!ipsw.erases(0x8012, 12));
        assert_eq!(store.snapshot().images[0].os, "macOS");
    }

    #[test]
    fn a_mixed_archive_uses_the_same_board_family_for_the_offer_and_the_worker() {
        for models in [["Macmini9,1", "iPad13,18"], ["iPad13,18", "Macmini9,1"]] {
            let temp = tempfile::tempdir().unwrap();
            let shelf = Shelf::new();
            for model in models {
                shelf.sign(model, &[("26.0", "25A354")]);
            }
            let store = open(temp.path(), shelf).unwrap();
            let local = temp.path().join("Mixed.ipsw");
            archive(&local, "26.0", "25A354", &models);
            let archive = import(&store, &local).unwrap();
            assert_eq!(archive.system(), None);
            for (board, os) in [(34, "macOS"), (20, "iPadOS")] {
                let offered = store.offer(0x8103, board).held.unwrap();
                assert_eq!(offered.os, os);
                let image = store
                    .obtain(0x8103, board, &Choice::Build(offered.build), |_, _| {
                        bail!("unexpected download")
                    })
                    .unwrap();
                assert_eq!(image.os, os);
            }
        }
    }

    #[test]
    fn an_import_is_published_whole_or_not_at_all() {
        let temp = tempfile::tempdir().unwrap();
        let local = temp.path().join("Mini.ipsw");
        archive(&local, "25.0", "release/candidate", &["Macmini9,1"]);
        let dir = temp.path().join("store");
        let store = open(&dir, Shelf::new()).unwrap();
        let whole = fs::read(&local).unwrap();
        let cut = &whole[..whole.len() / 2];
        assert!(
            store
                .import("Mini.ipsw", &mut &cut[..], whole.len() as u64)
                .is_err()
        );
        assert!(
            store
                .import("Mini.ipsw", &mut &cut[..], cut.len() as u64)
                .is_err()
        );
        assert!(
            store
                .import("../Mini.ipsw", &mut &whole[..], whole.len() as u64)
                .is_err()
        );
        assert_eq!(files(&dir.join("cache")), Vec::<String>::new());
        assert!(store.snapshot().images.is_empty());
        let added = import(&store, &local).unwrap();
        assert_eq!(files(&dir.join("cache")), ["Mini.ipsw"]);
        assert_eq!(fs::read(added.path()).unwrap(), whole);
        // The worker writes the index at startup. The models are listed once it has.
        store.catalog().unwrap();
        fs::remove_dir_all(dir.join("cache")).unwrap();
        let again = import(&store, &local).unwrap();
        assert_eq!(fs::read(again.path()).unwrap(), whole);
        assert_eq!(store.snapshot().images.len(), 1);
    }

    const MODELS: [&str; 4] = ["Macmini9,1", "iPad13,18", "iPad13,19", "iBridge2,1"];

    fn board(model: &str) -> u32 {
        match model {
            "Macmini9,1" => 34,
            "iPad13,18" => 20,
            "iPad15,7" => 22,
            "MacBookAir10,1" => 35,
            "iBridge2,1" => 40,
            "iBridge2,4" => 12,
            _ => 21,
        }
    }

    fn archive(path: &Path, version: &str, build: &str, models: &[&str]) {
        write_archive(File::create(path).unwrap(), version, build, models);
    }

    fn write_archive<W: Write + Seek>(file: W, version: &str, build: &str, models: &[&str]) -> W {
        let kinds: String = models
            .iter()
            .map(|model| format!("<string>{model}</string>"))
            .collect();
        let identities: String = models
            .iter()
            .map(|model| {
                let chip = if model.starts_with("iBridge2,") {
                    "0x8012"
                } else {
                    "0x8103"
                };
                format!(
                    r#"<dict>
                    <key>ApChipID</key><string>{chip}</string>
                    <key>ApBoardID</key><integer>{}</integer>
                    <key>Info</key><dict>
                        <key>DeviceClass</key><string>j274ap</string>
                        <key>Variant</key><string>Customer Erase Install (IPSW)</string>
                    </dict>
                    </dict>"#,
                    board(model)
                )
            })
            .collect();
        let manifest = format!(
            r#"<?xml version="1.0"?><plist version="1.0"><dict>
            <key>ProductVersion</key><string>{version}</string>
            <key>ProductBuildVersion</key><string>{build}</string>
            <key>SupportedProductTypes</key><array>{kinds}</array>
            <key>BuildIdentities</key><array>{identities}</array>
            </dict></plist>"#
        );
        let mut zip = ZipWriter::new(file);
        let options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .last_modified_time(zip::DateTime::default());
        zip.start_file("BuildManifest.plist", options).unwrap();
        zip.write_all(manifest.as_bytes()).unwrap();
        zip.finish().unwrap()
    }

    pub(crate) struct Shelf {
        releases: Mutex<BTreeMap<String, Vec<(String, String)>>>,
        shared: Mutex<Vec<&'static str>>,
        fetches: AtomicUsize,
        fail: Mutex<Option<String>>,
        served_build: Mutex<Option<String>>,
        finish: Mutex<Option<(SyncSender<()>, Receiver<()>)>>,
        slow: AtomicBool,
        offline: AtomicBool,
    }

    impl Shelf {
        fn new() -> Arc<Self> {
            let shelf = Self {
                releases: Mutex::default(),
                shared: Mutex::default(),
                fetches: AtomicUsize::new(0),
                fail: Mutex::default(),
                served_build: Mutex::default(),
                finish: Mutex::default(),
                slow: AtomicBool::new(false),
                offline: AtomicBool::new(false),
            };
            shelf.release("Macmini9,1", "26.0", "25A354");
            shelf.release("iPad13,18", "26.0", "23A340");
            Arc::new(shelf)
        }

        /// Keeps the catalog a test writes into the index.
        pub(crate) fn offline() -> Arc<Self> {
            let shelf = Self::new();
            shelf.offline.store(true, Ordering::SeqCst);
            shelf
        }

        fn sign(&self, model: &str, releases: &[(&str, &str)]) {
            let releases = releases
                .iter()
                .map(|(version, build)| ((*version).into(), (*build).into()))
                .collect();
            self.releases.lock().unwrap().insert(model.into(), releases);
        }

        fn release(&self, model: &str, version: &str, build: &str) {
            self.sign(model, &[(version, build)]);
        }

        fn archive(&self, version: &str, build: &str, models: &[&str]) -> Vec<u8> {
            let served = self.served_build.lock().unwrap();
            write_archive(
                io::Cursor::new(Vec::new()),
                version,
                served.as_deref().unwrap_or(build),
                models,
            )
            .into_inner()
        }

        fn pause_before_return(&self) -> (Receiver<()>, SyncSender<()>) {
            let (done, staged) = mpsc::sync_channel(1);
            let (resume, wait) = mpsc::sync_channel(1);
            *self.finish.lock().unwrap() = Some((done, wait));
            (staged, resume)
        }

        fn fetched(&self) -> usize {
            self.fetches.load(Ordering::SeqCst)
        }
    }

    impl Catalog for Arc<Shelf> {
        fn devices(&self) -> Result<Vec<Device>> {
            ensure!(!self.offline.load(Ordering::SeqCst), "no route");
            let mut models: BTreeSet<_> = MODELS.map(String::from).into();
            models.extend(self.releases.lock().unwrap().keys().cloned());
            Ok(models
                .into_iter()
                .map(|identifier| Device {
                    name: format!("A {identifier}"),
                    hardware: vec![(0x8103, board(&identifier))],
                    identifier,
                })
                .collect())
        }

        fn releases(&self, identifier: &str) -> Result<Vec<Firmware>> {
            ensure!(!self.offline.load(Ordering::SeqCst), "no route");
            let shared = self.shared.lock().unwrap();
            let models = if shared.contains(&identifier) {
                shared.join("+")
            } else {
                identifier.to_owned()
            };
            let releases = self.releases.lock().unwrap();
            Ok(releases
                .get(identifier)
                .into_iter()
                .flatten()
                .map(|(version, build)| {
                    let archive =
                        self.archive(version, build, &models.split('+').collect::<Vec<_>>());
                    Firmware {
                        url: format!(
                            "https://updates.cdn-apple.com/x/{}_{build}.ipsw",
                            models.replace('+', "_")
                        ),
                        version: version.clone(),
                        build: build.clone(),
                        sha256: Some(format!("{:x}", Sha256::digest(&archive))),
                        bytes: archive.len() as u64,
                    }
                })
                .collect())
        }

        fn fetch(
            &self,
            firmware: &Firmware,
            part: &Path,
            progress: &mut dyn FnMut(u64) -> Result<()>,
        ) -> Result<()> {
            self.fetches.fetch_add(1, Ordering::SeqCst);
            if let Some(error) = self.fail.lock().unwrap().clone() {
                bail!(error);
            }
            while self.slow.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(5));
                progress(0)?;
            }
            let models: Vec<&str> = firmware.file_name()?.split('_').collect();
            let models = &models[..models.len() - 1];
            let contents = self.archive(&firmware.version, &firmware.build, models);
            fs::write(part, contents)?;
            progress(firmware.bytes)?;
            if let Some((done, wait)) = self.finish.lock().unwrap().take() {
                done.send(())?;
                wait.recv_timeout(Duration::from_secs(5))?;
            }
            Ok(())
        }
    }

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < deadline, "{what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn builds(store: &Store) -> Vec<String> {
        let images = store.snapshot().images;
        let ready = images.into_iter().filter(|image| image.ready);
        let mut builds: Vec<String> = ready.map(|image| image.build).collect();
        builds.sort();
        builds
    }

    fn relist(store: &Store) {
        store.0.lock().listings.clear();
    }

    fn catalog(store: &Store) -> Vec<String> {
        let models = store.catalog().unwrap().into_iter();
        let mut identifiers: Vec<String> = models.map(|model| model.identifier).collect();
        identifiers.sort();
        identifiers
    }

    #[test]
    fn signing_and_image_identity_are_specific_to_the_selected_model() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let shelf = Shelf::new();
        shelf.release("MacBookAir10,1", "27.2.1", "26B131");
        shelf.sign("Mac18,1", &[("28.0", "27A1"), ("27.2.1", "26B7131")]);
        shelf.release("Mac17,10", "27.2.1", "26B8132");
        for id in ["iPad13,18", "iPad15,7"] {
            shelf.release(id, "27.3", "24C69");
        }
        let store = open(temp.path(), shelf)?;
        for (model, expected) in [
            ("MacBookAir10,1", vec!["26B131"]),
            ("Mac18,1", vec!["27A1", "26B7131"]),
            ("Mac17,10", vec!["26B8132"]),
        ] {
            let builds: Vec<_> = store
                .releases(model)?
                .into_iter()
                .map(|r| r.build)
                .collect();
            assert_eq!(builds, expected);
        }
        store.download("iPad13,18", Some("24C69"))?;
        until("the iPad download", || !builds(&store).is_empty());
        let stored = store.snapshot().images[0].id.clone();
        assert_eq!(
            store.releases("iPad13,18")?[0].image.as_ref(),
            Some(&stored)
        );
        assert_ne!(store.releases("iPad15,7")?[0].image.as_ref(), Some(&stored));
        assert!(store.offer(0x8103, board("iPad15,7")).held.is_none());
        Ok(())
    }

    #[test]
    fn a_name_collision_never_overwrites_a_different_image() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let local = temp.path().join("Mini.ipsw");
        let store = open(&temp.path().join("store"), Shelf::new())?;
        archive(&local, "25.0", "24A1", &["Macmini9,1"]);
        let first = import(&store, &local)?;
        let bytes = fs::read(first.path())?;
        archive(&local, "26.0", "25A1", &["Macmini9,1"]);
        let second = import(&store, &local)?;
        assert_ne!(first.path(), second.path());
        assert_eq!(fs::read(first.path())?, bytes);
        assert_eq!(fs::read(second.path())?, fs::read(local)?);
        assert_eq!(store.snapshot().images.len(), 2);
        Ok(())
    }

    #[test]
    fn reimport_repairs_a_changed_image_only_after_the_last_lease() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let local = temp.path().join("Mini.ipsw");
        archive(&local, "26.0", "25A354", &["Macmini9,1"]);
        let store = open(temp.path(), Shelf::offline())?;
        let cached = import(&store, &local)?;
        let obtain = || {
            store.obtain(0x8103, 34, &Choice::Build("25A354".into()), |_, _| {
                bail!("waited")
            })
        };
        let first = obtain()?;
        let last = obtain()?;
        import(&store, &local)?;
        first.check_unchanged()?;

        let cut = cached.bytes() / 2;
        File::options()
            .write(true)
            .open(cached.path())?
            .set_len(cut)?;
        assert!(store.snapshot().images.is_empty());
        assert!(store.offer(0x8103, 34).held.is_none());
        assert!(obtain().is_err());
        drop(first);
        assert!(import(&store, &local).is_err());
        assert_eq!(fs::metadata(last.path())?.len(), cut);
        drop(last);

        let repaired = import(&store, &local)?;
        assert_eq!(repaired.path(), cached.path());
        assert_eq!(fs::read(repaired.path())?, fs::read(&local)?);
        assert_eq!(builds(&store), ["25A354"]);
        obtain()?.check_unchanged()
    }

    #[test]
    fn a_changed_image_needs_a_fresh_download_even_at_the_same_length() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let shelf = Shelf::new();
        let store = open(temp.path(), shelf.clone())?;
        let obtain = || store.obtain(0x8103, 34, &Choice::Newest { latest: false }, |_, _| Ok(()));
        let lease = obtain()?;
        let path = lease.path().to_owned();
        let original = fs::read(&path)?;
        fs::write(&path, vec![0; original.len()])?;
        assert!(store.snapshot().images.is_empty());
        assert!(obtain().is_err());
        assert_eq!(shelf.fetched(), 1);
        drop(lease);
        store.download("Macmini9,1", None)?;
        until("the replacement to be verified", || {
            builds(&store) == ["25A354"]
        });
        assert_eq!(fs::read(obtain()?.path())?, original);
        assert_eq!(shelf.fetched(), 2);
        Ok(())
    }

    #[test]
    fn a_failed_remove_keeps_the_image_indexed() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = open(temp.path(), Shelf::offline())?;
        let local = temp.path().join("Mini.ipsw");
        archive(&local, "26.0", "25A354", &["Macmini9,1"]);
        let cached = import(&store, &local)?;
        let id = &store.snapshot().images[0].id;
        fs::rename(cached.path(), &local)?;
        fs::create_dir(cached.path())?;
        assert!(store.remove(id).is_err());
        fs::remove_dir(cached.path())?;
        fs::rename(&local, cached.path())?;
        store.remove(id)?;
        assert!(!cached.path().exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_archive_survives_startup() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir()?;
        let cache = temp.path().join("cache");
        fs::create_dir(&cache)?;
        let local = cache.join("Mini.ipsw");
        archive(&local, "26.0", "25A354", &["Macmini9,1"]);
        fs::set_permissions(&local, fs::Permissions::from_mode(0o000))?;
        let store = open(temp.path(), Shelf::new())?;
        until("the startup scan", || {
            !store.0.lock().saved.devices.is_empty()
        });
        fs::set_permissions(&local, fs::Permissions::from_mode(0o600))?;
        PreparedIpsw::open(&local)?;
        Ok(())
    }

    #[test]
    fn only_duplicate_model_names_need_an_identifier_even_when_filtered() {
        let devices = [
            ("Mac15,14", "Mac Studio (2025)"),
            ("Mac16,9", "Mac Studio (2025)"),
            ("Mac14,8", "Mac Pro (2023)"),
        ]
        .map(|(id, name)| Device {
            identifier: id.into(),
            name: name.into(),
            hardware: vec![],
        });
        let (models, _) = model_details(&devices, &["Mac15,14".into(), "Mac14,8".into()]);
        assert!(!models[0].ambiguous);
        assert!(models[1].ambiguous);
        assert_eq!(models[1].identifier, "Mac15,14");
    }

    #[test]
    fn importing_an_active_download_publishes_only_the_verified_file() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let shelf = Shelf::new();
        let (done, resume) = shelf.pause_before_return();
        let store = open(temp.path(), shelf.clone())?;
        store.download("Macmini9,1", None)?;
        done.recv_timeout(Duration::from_secs(5))?;
        let contents = shelf.archive("26.0", "25A354", &["Macmini9,1"]);
        store.import("Mini.ipsw", &mut contents.as_slice(), contents.len() as u64)?;
        let snapshot = store.snapshot();
        resume.send(())?;
        assert!(snapshot.fetch.is_none());
        assert_eq!(snapshot.images.len(), 1);
        let image = &snapshot.images[0];
        assert!(image.ready);
        assert!(store.cancel_download(&image.id).is_err());
        store.download("iPad13,18", None)?;
        until("the next transfer", || builds(&store).len() == 2);
        assert_eq!(store.snapshot().images[0], *image);
        Ok(())
    }

    #[test]
    fn the_queue_can_cancel_one_file_and_retry_another() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = Shelf::new();
        let (done, resume) = shelf.pause_before_return();
        let store = open(temp.path(), shelf.clone()).unwrap();
        store.download("Macmini9,1", None).unwrap();
        done.recv_timeout(Duration::from_secs(5)).unwrap();
        store.download("iPad13,18", None).unwrap();
        let snapshot = store.snapshot();
        assert_eq!(snapshot.images.len(), 2);
        let id = &snapshot.images[1].id;
        store.cancel_download(id).unwrap();
        assert_eq!(snapshot.fetch, store.snapshot().fetch);
        *shelf.fail.lock().unwrap() = Some("Missing archive".into());
        store.download("iPad13,18", None).unwrap();
        resume.send(()).unwrap();
        until("second transfer fails", || {
            store.snapshot().images.iter().any(|i| i.error.is_some())
        });
        *shelf.fail.lock().unwrap() = None;
        store.retry_download(id).unwrap();
        until("retry to finish", || builds(&store).len() == 2);
        assert!(store.retry_download(id).is_err());
        assert_eq!(shelf.fetched(), 3);
    }

    #[test]
    fn a_failed_download_keeps_its_partial_file_while_the_queue_advances() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let shelf = Shelf::new();
        let store = open(temp.path(), shelf.clone())?;
        *shelf.fail.lock().unwrap() = Some("Connection lost".into());
        store.download("Macmini9,1", None)?;
        until("the transfer to fail", || {
            store.snapshot().images.iter().any(|i| i.error.is_some())
        });
        let id = &store.snapshot().images[0].id;
        let part = temp.path().join("cache").join(format!("{id}.ipsw.part"));
        fs::write(&part, b"first bytes")?;

        *shelf.fail.lock().unwrap() = None;
        store.download("iPad13,18", None)?;
        until("the next transfer to finish", || {
            builds(&store) == ["23A340"]
        });
        assert_eq!(fs::read(&part)?, b"first bytes");
        store.cancel_download(id)?;
        assert!(!part.exists());
        Ok(())
    }

    #[test]
    fn an_interrupted_download_can_be_retried_dismissed_or_imported() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let shelf = Shelf::new();
        let (written, resume) = shelf.pause_before_return();
        let store = open(temp.path(), shelf.clone())?;
        store.download("Macmini9,1", None)?;
        written.recv_timeout(Duration::from_secs(5))?;
        let id = store.snapshot().fetch.unwrap().id;
        let index = fs::read(store.0.cache.join("index.json"))?;
        let bytes = fs::read(partial(&store.0.cache, &id))?;
        resume.send(())?;
        let prefix = &bytes[..bytes.len() / 2];

        // Reopen the on-disk state from mid-transfer, before a failure could be recorded.
        for action in ["retry", "dismiss", "import"] {
            let root = tempfile::tempdir()?;
            let cache = root.path().join("cache");
            fs::create_dir(&cache)?;
            fs::write(cache.join("index.json"), &index)?;
            let part = partial(&cache, &id);
            fs::write(&part, prefix)?;
            let shelf = Shelf::new();
            let recovered = open(root.path(), shelf.clone())?;
            let snapshot = recovered.snapshot();
            assert!(snapshot.fetch.is_none());
            assert_eq!(snapshot.images.len(), 1);
            let pending = &snapshot.images[0];
            assert_eq!(pending.id, id);
            assert!(!pending.ready && !pending.in_use && pending.error.is_some());
            recovered.download("iPad13,18", None)?;
            until("the unrelated transfer", || {
                builds(&recovered) == ["23A340"]
            });
            assert_eq!(fs::read(&part)?, prefix);
            assert_eq!(shelf.fetched(), 1);
            match action {
                "retry" => recovered.retry_download(&id)?,
                "dismiss" => recovered.cancel_download(&id)?,
                _ => {
                    recovered.import("Mini.ipsw", &mut bytes.as_slice(), bytes.len() as u64)?;
                }
            }
            until("the partial to be resolved", || {
                recovered.snapshot().images.iter().all(|image| image.ready)
            });
            assert_eq!(
                builds(&recovered).contains(&"25A354".to_owned()),
                action != "dismiss"
            );
            assert!(!part.exists());
        }
        Ok(())
    }

    #[test]
    fn a_partial_download_resumes_and_verifies_the_whole_archive() -> Result<()> {
        use std::{
            io::{BufRead, BufReader},
            net::TcpListener,
        };
        let server = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}/archive.ipsw", server.local_addr()?);
        let response = thread::spawn(move || -> Result<()> {
            let (mut client, _) = server.accept()?;
            let headers = BufReader::new(&client)
                .lines()
                .map_while(Result::ok)
                .take_while(|s| !s.is_empty())
                .collect::<Vec<_>>();
            assert!(
                headers
                    .iter()
                    .any(|h| h.eq_ignore_ascii_case("Range: bytes=4-"))
            );
            client.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Length: 4\r\nContent-Range: bytes 4-7/8\r\n\r\n5678")?;
            Ok(())
        });
        let temp = tempfile::tempdir()?;
        let cache = temp.path().join("cache");
        fs::create_dir(&cache)?;
        let sum = format!("{:x}", Sha256::digest(b"12345678"));
        let part = cache.join(format!("{sum}.ipsw.part"));
        fs::write(&part, b"1234")?;
        let store = open(temp.path(), Shelf::new())?;
        store.download("Macmini9,1", None)?;
        until("the unrelated download", || builds(&store) == ["25A354"]);
        let firmware = Firmware {
            version: "27.3".into(),
            build: "26C62".into(),
            url,
            bytes: 8,
            sha256: Some(sum),
        };
        Network::new()?.fetch(&firmware, &part, &mut |_| Ok(()))?;
        response.join().unwrap()?;
        assert_eq!(fs::read(part)?, b"12345678");
        Ok(())
    }

    #[test]
    fn the_picker_filters_by_restore_support_without_losing_model_identities() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let shelf = Shelf::new();
        let excluded = [
            "Watch5,4",
            "AudioAccessory1,1",
            "AudioAccessory6,1",
            "AppleTV6,2",
            "iPhone1,1",
        ];
        let supported = [
            "AudioAccessory5,1",
            "AudioAccessory11,1",
            "AppleTV3,2",
            "AppleTV5,3",
            "iPhone1,2",
        ];
        for id in excluded {
            shelf.release(id, "26.6", "23L773");
        }
        for id in supported {
            shelf.sign(id, &[]);
        }
        let store = open(temp.path(), shelf)?;
        let models = catalog(&store);
        for id in excluded {
            assert!(!models.iter().any(|model| model == id));
            assert_eq!(store.device_name(Some(id), None), Some(format!("A {id}")));
        }
        for id in supported {
            assert!(models.iter().any(|model| model == id));
        }
        Ok(())
    }

    #[test]
    fn the_cached_catalog_does_not_depend_on_signing_lookups() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = Shelf::new();
        let store = open(temp.path(), shelf.clone()).unwrap();
        let models = catalog(&store);
        shelf.offline.store(true, Ordering::SeqCst);
        // Even a stalled refresh must not block a cached picker or a known device.
        let _refreshing = store.0.devices_asked.lock().unwrap();
        assert_eq!(catalog(&store), models);
        assert_eq!(
            store
                .model_for(0x8103, board("iPad13,19"))
                .unwrap()
                .identifier,
            "iPad13,19"
        );
        assert!(store.releases("iPad13,19").is_err());
    }

    #[test]
    fn an_image_address_must_be_a_file_on_one_of_apples_hosts() {
        let firmware = |url: &str| Firmware {
            version: String::new(),
            build: String::new(),
            url: url.into(),
            sha256: None,
            bytes: 0,
        };
        assert_eq!(
            firmware(
                "https://updates.cdn-apple.com/2026/a-b/UniversalMac_27.2.1_26B131_Restore.ipsw"
            )
            .file_name()
            .unwrap(),
            "UniversalMac_27.2.1_26B131_Restore.ipsw"
        );
        for url in [
            "http://updates.cdn-apple.com/a.ipsw",
            "https://updates.cdn-apple.com.example.org/a.ipsw",
            "https://user@updates.cdn-apple.com/a.ipsw",
            "https://example.org/a.ipsw",
            "https://updates.cdn-apple.com/a.zip",
            "https://updates.cdn-apple.com/.ipsw",
            "https://updates.cdn-apple.com/a%2F..%2Fb.ipsw",
            "https://updates.cdn-apple.com/a.ipsw?x=1",
        ] {
            assert!(firmware(url).file_name().is_err(), "{url}");
        }
    }

    #[test]
    fn the_signed_releases_are_listed_newest_first() {
        let digest = "B546FE71E7684F3D29A589171C3DA480D19739B066CB2122B53FB69153A43FC6";
        let listing = |newest: &str| -> Listing {
            serde_json::from_str(&format!(
                r#"{{"identifier": "Macmini9,1", "firmwares": [
                {{"version": "27.3", "buildid": "26C1", "signed": false, "filesize": 4,
                 "url": "https://updates.cdn-apple.com/a/d.ipsw", "sha256sum": null}},
                {{"version": "27.2.1", "buildid": "26B131", "signed": true, "filesize": 3,
                 "url": "https://updates.cdn-apple.com/a/c.ipsw", "sha256sum": {newest}}},
                {{"version": "27.2", "buildid": "26B100", "signed": true, "filesize": 2,
                 "url": "https://updates.cdn-apple.com/a/b.ipsw", "sha256sum": "00"}},
                {{"version": "26.6", "buildid": "25G80", "signed": true, "filesize": 1,
                 "url": "https://updates.cdn-apple.com/a/a.ipsw", "sha256sum": "{digest}"}}]}}"#
            ))
            .unwrap()
        };
        let signed_builds = signed(listing(&format!(r#""{digest}""#)));
        assert!(
            signed_builds
                .iter()
                .any(|release| release.build == "26B100" && release.sha256.is_none())
        );
        let releases = downloadable(signed_builds).unwrap();
        let builds: Vec<&str> = releases.iter().map(|r| r.build.as_str()).collect();
        assert_eq!(builds, ["26B131", "25G80"]);
        assert_eq!(releases[0].bytes, 3);
        assert!(releases[0].sha256.as_ref().unwrap().starts_with("b546fe71"));
        assert!(downloadable(signed(listing("null"))).is_err());
        let unsigned: Listing = serde_json::from_str(r#"{"firmwares": []}"#).unwrap();
        assert!(signed(unsigned).is_empty());
    }

    #[test]
    fn an_image_the_system_clears_from_the_cache_is_fetched_again() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = Shelf::new();
        let store = open(temp.path(), shelf.clone()).unwrap();
        let fetched = store
            .obtain(0x8103, 34, &Choice::Newest { latest: false }, |_, _| Ok(()))
            .unwrap();
        let cache = temp.path().join("cache");
        assert!(fetched.path().starts_with(&cache));
        let name = fetched.path().file_name().unwrap().to_str().unwrap();
        let contents = fs::read(fetched.path()).unwrap();
        fs::remove_dir_all(&cache).unwrap();
        assert!(open(temp.path(), shelf.clone()).is_err());
        assert!(store.snapshot().images.is_empty());
        assert!(store.offer(0x8103, 34).held.is_none());
        let reimport = |bytes: &[u8]| store.import(name, &mut &bytes[..], bytes.len() as u64);
        assert!(reimport(&contents).is_err());
        let other = temp.path().join("other.ipsw");
        archive(&other, "26.1", "25B1", &["Macmini9,1"]);
        assert!(reimport(&fs::read(other).unwrap()).is_err());
        assert!(!fetched.path().exists());
        drop(fetched);
        store.download("Macmini9,1", None).unwrap();
        until("the requested image to return", || {
            store.snapshot().images.iter().any(|image| image.ready)
        });
        let again = store
            .obtain(0x8103, 34, &Choice::Newest { latest: false }, |_, _| Ok(()))
            .unwrap();
        assert!(again.path().is_file());
        assert_eq!(shelf.fetched(), 2);
        assert_eq!(builds(&store), ["25A354"]);
    }

    #[test]
    fn a_restore_fetches_the_newest_release_and_the_next_reuses_it() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = Shelf::new();
        // The fetch can't finish until the restore has been told it is waiting.
        let (_staged, resume) = shelf.pause_before_return();
        let store = open(temp.path(), shelf.clone()).unwrap();
        assert!(store.model_for(0x8103, 99).is_err());
        assert_eq!(store.offer(0x8103, 34).held, None);
        let mut waits = 0;
        let image = store
            .obtain(0x8103, 34, &Choice::Newest { latest: false }, |_, _| {
                waits += 1;
                let _ = resume.try_send(());
                Ok(())
            })
            .unwrap();
        assert_eq!(image.build_version, "25A354");
        assert!(waits > 0);
        let images = store.snapshot().images;
        assert_eq!(images.len(), 1);
        assert!(images[0].ready);
        assert_eq!(images[0].os, "macOS");
        assert_eq!(images[0].models[0].name, "A Macmini9,1");
        assert_eq!(images[0].models[0].identifier, "Macmini9,1");
        for latest in [false, true] {
            store
                .obtain(0x8103, 34, &Choice::Newest { latest }, |_, _| {
                    bail!("waited")
                })
                .unwrap();
        }
        assert_eq!(shelf.fetched(), 1);
        drop(image);
        drop(store);

        let shelf = Shelf::new();
        until("the store to be free", || {
            open(temp.path(), shelf.clone()).is_ok_and(|store| {
                assert!(open(temp.path(), shelf.clone()).is_err());
                assert_eq!(builds(&store), ["25A354"]);
                true
            })
        });
    }

    #[test]
    fn a_newer_release_is_offered_and_fetched_only_when_asked_for() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = Shelf::new();
        let store = open(temp.path(), shelf.clone()).unwrap();
        store
            .obtain(0x8103, 34, &Choice::Newest { latest: false }, |_, _| Ok(()))
            .unwrap();
        shelf.sign("Macmini9,1", &[("26.1", "25B78"), ("26.0", "25A354")]);
        relist(&store);
        let offer = store.offer(0x8103, 34);
        assert_eq!(offer.latest.as_ref().unwrap().build, "25B78");
        assert_eq!(offer.latest.as_ref().unwrap().os, "macOS");
        assert_eq!(offer.held.as_ref().unwrap().build, "25A354");
        assert_eq!(offer.problem, None);

        let held = store
            .obtain(0x8103, 34, &Choice::Newest { latest: false }, |_, _| {
                bail!("waited")
            })
            .unwrap();
        assert_eq!(held.build_version, "25A354");
        let newest = store
            .obtain(0x8103, 34, &Choice::Newest { latest: true }, |_, _| Ok(()))
            .unwrap();
        assert_eq!(newest.build_version, "25B78");
        assert_eq!(shelf.fetched(), 2);
        assert_eq!(builds(&store), ["25A354", "25B78"]);
        let reused = store
            .obtain(0x8103, 34, &Choice::Newest { latest: false }, |_, _| {
                bail!("waited")
            })
            .unwrap();
        assert_eq!(reused.build_version, "25B78");
        let offer = store.offer(0x8103, 34);
        assert_eq!(offer.held.unwrap().build, offer.latest.unwrap().build);
    }

    #[test]
    fn a_confirmed_build_is_the_one_installed() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = Shelf::new();
        let store = open(temp.path(), shelf.clone()).unwrap();
        let build = |build: &str| Choice::Build(build.into());
        store
            .obtain(0x8103, 34, &build("25A354"), |_, _| Ok(()))
            .unwrap();
        shelf.sign("Macmini9,1", &[("26.1", "25B78"), ("26.0", "25A354")]);
        relist(&store);
        let newest = store
            .obtain(0x8103, 34, &build("25B78"), |_, _| Ok(()))
            .unwrap();
        assert_eq!(newest.build_version, "25B78");
        // A newer image in the store doesn't replace the one confirmed.
        let held = store
            .obtain(0x8103, 34, &build("25A354"), |_, _| bail!("waited"))
            .unwrap();
        assert_eq!(held.build_version, "25A354");
        let error = store
            .obtain(0x8103, 34, &build("24G84"), |_, _| bail!("waited"))
            .unwrap_err();
        assert!(
            format!("{error:#}").contains("no longer signs 24G84"),
            "{error:#}"
        );
        assert_eq!(shelf.fetched(), 2);
    }

    #[test]
    fn an_image_apple_no_longer_signs_gives_way_to_the_newest() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = Shelf::new();
        let store = open(temp.path(), shelf.clone()).unwrap();
        let old = store
            .obtain(0x8103, 20, &Choice::Newest { latest: false }, |_, _| Ok(()))
            .unwrap();
        assert_eq!(old.build_version, "23A340");
        shelf.release("iPad13,18", "26.1", "23B85");
        relist(&store);
        assert_eq!(store.offer(0x8103, 20).held, None);
        let old_path = old.path().to_owned();
        let new = store
            .obtain(0x8103, 20, &Choice::Newest { latest: false }, |_, _| Ok(()))
            .unwrap();
        assert_eq!(new.build_version, "23B85");
        assert!(old.path().exists());
        drop(old);
        store
            .obtain(0x8103, 20, &Choice::Newest { latest: false }, |_, _| {
                bail!("waited")
            })
            .unwrap();
        assert!(!old_path.exists());
        assert_eq!(builds(&store), ["23B85"]);
        assert_eq!(shelf.fetched(), 2);
    }

    #[test]
    fn the_image_in_the_store_serves_while_the_catalog_cannot_be_asked() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = Shelf::new();
        let store = open(temp.path(), shelf.clone()).unwrap();
        store
            .obtain(0x8103, 34, &Choice::Newest { latest: false }, |_, _| Ok(()))
            .unwrap();
        shelf.offline.store(true, Ordering::SeqCst);
        relist(&store);
        let offer = store.offer(0x8103, 34);
        assert_eq!(offer.latest, None);
        assert_eq!(offer.held.unwrap().build, "25A354");
        assert!(offer.problem.unwrap().contains("no route"));
        for latest in [false, true] {
            let image = store
                .obtain(0x8103, 34, &Choice::Newest { latest }, |_, _| {
                    bail!("waited")
                })
                .unwrap();
            assert_eq!(image.build_version, "25A354");
        }
        let error = store
            .obtain(0x8103, 20, &Choice::Newest { latest: false }, |_, _| Ok(()))
            .unwrap_err();
        assert!(format!("{error:#}").contains("no route"), "{error:#}");
    }

    #[test]
    fn archives_of_one_build_for_different_models_are_distinct() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = Shelf::new();
        shelf.release("iPad13,18", "26.0", "25A354");
        let store = open(temp.path(), shelf.clone()).unwrap();
        let mac = store
            .obtain(0x8103, 34, &Choice::Newest { latest: false }, |_, _| Ok(()))
            .unwrap();
        let ipad = store
            .obtain(0x8103, 20, &Choice::Newest { latest: false }, |_, _| Ok(()))
            .unwrap();
        assert_eq!(mac.build_version, ipad.build_version);
        assert_ne!(mac.path(), ipad.path());
        assert!(ipad.erases(0x8103, 20) && !mac.erases(0x8103, 20));
        assert_eq!(shelf.fetched(), 2);
        let mac_id = mac.id.clone();
        let mac_path = mac.path().to_owned();
        let ipad_path = ipad.path().to_owned();
        drop(mac);
        store.remove(&mac_id).unwrap();
        let ipad_id = ipad.id.clone();
        assert!(store.remove(&ipad_id).is_err());
        assert!(!mac_path.exists() && ipad.path().exists());
        assert_eq!(builds(&store), ["25A354"]);
        assert!(matches!(
            store
                .pick(0x8103, 20, &Choice::Newest { latest: false })
                .unwrap(),
            Pick::Held(_)
        ));
        drop(ipad);
        store.remove(&ipad_id).unwrap();
        assert!(!ipad_path.exists());
    }

    #[test]
    fn models_that_share_an_archive_fetch_it_once() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = Shelf::new();
        *shelf.shared.lock().unwrap() = vec!["iPad13,18", "iPad13,19"];
        shelf.release("iPad13,19", "26.0", "23A340");
        let store = open(temp.path(), shelf.clone()).unwrap();
        let asking: Vec<_> = [20, 21, 21]
            .map(|board| {
                let store = store.clone();
                thread::spawn(move || {
                    store
                        .obtain(0x8103, board, &Choice::Newest { latest: false }, |_, _| {
                            Ok(())
                        })
                        .unwrap()
                })
            })
            .into();
        let images: Vec<_> = asking
            .into_iter()
            .map(|asked| asked.join().unwrap())
            .collect();
        assert!(images.iter().all(|image| image.path() == images[0].path()));
        assert_eq!(shelf.fetched(), 1);
        let images = store.snapshot().images;
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].os, "iPadOS");
        assert_eq!(
            images[0]
                .models
                .iter()
                .map(|m| m.identifier.as_str())
                .collect::<Vec<_>>(),
            ["iPad13,18", "iPad13,19"]
        );
    }

    #[test]
    fn any_signed_release_can_be_fetched_ahead_of_a_restore() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = Shelf::new();
        shelf.sign("Macmini9,1", &[("26.1", "25B78"), ("26.0", "25A354")]);
        let store = open(temp.path(), shelf.clone()).unwrap();
        let listed = store.releases("macmini9,1").unwrap();
        let listed: Vec<&str> = listed.iter().map(|r| r.build.as_str()).collect();
        assert_eq!(listed, ["25B78", "25A354"]);
        assert!(store.download("Macmini9,1", Some("25X1")).is_err());
        assert!(store.download("Mac99,9", None).is_err());

        store.download("Macmini9,1", Some("25A354")).unwrap();
        until("the older image", || builds(&store) == ["25A354"]);
        let image = store
            .obtain(0x8103, 34, &Choice::Newest { latest: false }, |_, _| {
                bail!("waited")
            })
            .unwrap();
        assert_eq!(image.build_version, "25A354");
        store.download("Macmini9,1", Some("25A354")).unwrap();
        store.download("Macmini9,1", None).unwrap();
        until("the newest image", || builds(&store).len() == 2);
        assert_eq!(shelf.fetched(), 2);
    }

    #[test]
    fn cancelling_a_download_cannot_remove_a_stored_archive() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = Shelf::new();
        shelf.slow.store(true, Ordering::SeqCst);
        let store = open(temp.path(), shelf.clone()).unwrap();
        store.download("Macmini9,1", None).unwrap();
        until("the download", || shelf.fetched() == 1);
        let snapshot = store.snapshot();
        let id = snapshot.fetch.unwrap().id;
        assert_eq!(snapshot.images.len(), 1);
        assert!(snapshot.images[0].id == id && !snapshot.images[0].ready);
        assert!(store.remove(&id).is_err());
        store.cancel_download(&id).unwrap();
        until("the download to end", || store.snapshot().fetch.is_none());
        assert!(store.snapshot().images.is_empty());
        assert_eq!(shelf.fetched(), 1);
        shelf.slow.store(false, Ordering::SeqCst);
        store.download("Macmini9,1", None).unwrap();
        until("the new request to publish", || !builds(&store).is_empty());
        assert!(store.cancel_download(&id).is_err());
        assert_eq!(builds(&store), ["25A354"]);
    }

    #[test]
    fn reopening_rechecks_an_image_changed_outside_the_store() {
        let temp = tempfile::tempdir().unwrap();
        let local = temp.path().join("Mini.ipsw");
        archive(&local, "25.0", "24A1", &["Macmini9,1"]);
        let dir = temp.path().join("store");
        let store = open(&dir, Shelf::new()).unwrap();
        let added = import(&store, &local).unwrap();
        drop(store);
        archive(added.path(), "25.0", "24A100", &["Macmini9,1"]);
        until("the store to be free", || {
            open(&dir, Shelf::new()).is_ok_and(|store| {
                until("the new file to be checked", || {
                    builds(&store) == ["24A100"]
                });
                true
            })
        });
    }

    #[test]
    fn migrating_an_index_keeps_imports_and_reuses_downloads() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let cache = temp.path().join("cache");
        fs::create_dir(&cache)?;
        let shelf = Shelf::new();
        let bytes = shelf.archive("26.0", "25A354", &["Macmini9,1"]);
        let sum = format!("{:x}", Sha256::digest(&bytes));
        let legacy = format!("{sum}.ipsw");
        fs::write(cache.join(&legacy), bytes)?;
        let imported = cache.join("Local.ipsw");
        archive(&imported, "25.0", "24A1", &["Macmini9,1"]);
        let mut old = vec![];
        for name in [&legacy[..], "Local.ipsw"] {
            let mut entry = serde_json::to_value(PreparedIpsw::open(cache.join(name))?)?;
            entry["name"] = name.into();
            old.push(entry);
        }
        fs::write(
            cache.join("index.json"),
            serde_json::to_vec(&serde_json::json!({"images": old, "devices": []}))?,
        )?;
        let store = open(temp.path(), shelf.clone())?;
        store.download("Macmini9,1", Some("25A354"))?;
        until("the old cache to be upgraded", || {
            store.snapshot().images.len() == 2 && !cache.join(&legacy).exists()
        });
        let import_id = digest(&imported)?;
        let paths = |s: &Store| {
            s.snapshot()
                .images
                .into_iter()
                .map(|i| (i.id, i.path))
                .collect::<BTreeMap<_, _>>()
        };
        let upgraded = paths(&store);
        assert_eq!(upgraded[&import_id].as_deref(), imported.to_str());
        assert_eq!(
            upgraded[&sum].as_deref(),
            cache.join("Macmini9,1_25A354.ipsw").to_str()
        );
        drop(store);
        until("the upgraded cache to reopen", || {
            open(temp.path(), shelf.clone()).is_ok_and(|s| {
                assert_eq!(paths(&s), upgraded);
                true
            })
        });
        assert_eq!(shelf.fetched(), 0);
        Ok(())
    }

    #[test]
    fn the_store_rebuilds_its_index_from_valid_cached_archives() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        fs::create_dir_all(&cache).unwrap();
        fs::write(
            cache.join("index.json"),
            r#"{"images": [{"path": "/a.ipsw"}]}"#,
        )
        .unwrap();
        archive(
            &cache.join("24A1-Mini.ipsw"),
            "25.0",
            "24A1",
            &["Macmini9,1"],
        );
        let archive_bytes = write_archive(
            io::Cursor::new(Vec::new()),
            "26.0",
            "25A354",
            &["Macmini9,1"],
        )
        .into_inner();
        let published = format!("{:x}.ipsw", Sha256::digest(&archive_bytes));
        fs::write(cache.join(&published), archive_bytes).unwrap();
        fs::write(cache.join("Broken.ipsw"), b"not an archive").unwrap();
        // Even a readable archive in staging has not been accepted for publication.
        archive(
            &cache.join("Other.ipsw.part"),
            "24.0",
            "Staged",
            &["Macmini9,1"],
        );
        archive(&cache.join(".import-x"), "24.0", "Upload", &["Macmini9,1"]);
        archive(
            &cache.join(format!("{}.ipsw", "a".repeat(64))),
            "24.0",
            "Replaced",
            &["Macmini9,1"],
        );
        let store = open(temp.path(), Shelf::new()).unwrap();
        until("the store to take its archives in", || {
            !store.0.lock().saved.devices.is_empty()
        });
        store.releases("Macmini9,1").unwrap();
        assert_eq!(store.snapshot().images.len(), 2);
        assert_eq!(
            files(&cache).into_iter().collect::<BTreeSet<_>>(),
            BTreeSet::from(["24A1-Mini.ipsw".to_owned(), "Macmini9,1_25A354.ipsw".into()])
        );
        assert!(!cache.join(".import-x").exists());
        let index = fs::read_to_string(cache.join("index.json")).unwrap();
        assert!(index.contains(r#""name": "24A1-Mini.ipsw""#), "{index}");
        assert!(
            !index.contains(&temp.path().display().to_string()),
            "{index}"
        );
        // Dropping the last handle signals the worker. Windows won't move
        // its parent directory until the worker releases images.lock.
        let lock = File::open(temp.path().join("images.lock")).unwrap();
        drop(store);
        until("the image worker to exit", || lock.try_lock().is_ok());
        // A concurrent fork can keep this probe's file description alive until exec.
        lock.unlock().unwrap();
        drop(lock);
        let moved = tempfile::tempdir().unwrap();
        let root = moved.path().join("moved");
        fs::rename(temp.path(), &root).unwrap();
        let store = open(&root, Shelf::new()).unwrap();
        let paths: Vec<_> = store
            .snapshot()
            .images
            .into_iter()
            .filter_map(|image| image.path)
            .collect();
        assert_eq!(paths.len(), 2);
        for path in paths {
            assert!(Path::new(&path).starts_with(&root) && Path::new(&path).is_file());
        }
    }

    #[test]
    fn only_interested_downloads_publish_after_the_last_progress_callback() {
        for (keep_waiter, explicit) in [(true, false), (false, true), (false, false)] {
            let temp = tempfile::tempdir().unwrap();
            let shelf = Shelf::new();
            let (done, resume) = shelf.pause_before_return();
            let store = open(temp.path(), shelf.clone()).unwrap();
            let Pick::Fetch(wanted) = store
                .pick(0x8103, 20, &Choice::Newest { latest: false })
                .unwrap()
            else {
                panic!("the store holds no image yet");
            };
            let first = store.queue(&wanted);
            let mut second = store.queue(&wanted);
            done.recv_timeout(Duration::from_secs(5)).unwrap();
            if explicit {
                store.download("iPad13,18", None).unwrap();
            }
            drop(first);
            if !keep_waiter {
                drop(second.take());
            }
            resume.send(()).unwrap();
            until("the download to finish", || {
                store.snapshot().fetch.is_none()
            });
            drop(second);
            assert_eq!(shelf.fetched(), 1);
            if explicit || keep_waiter {
                let Poll::Ready(image) = store.poll(&wanted).unwrap() else {
                    panic!("the requested archive should be ready");
                };
                image.check_unchanged().unwrap();
                assert_eq!(image.id, wanted.id());
                assert_eq!(builds(&store), ["23A340"]);
            } else {
                assert!(store.snapshot().images.is_empty());
                assert!(
                    !temp
                        .path()
                        .join("cache")
                        .join(wanted.firmware.file_name().unwrap())
                        .exists()
                );
            }
        }
    }

    #[test]
    fn a_restore_protects_a_shared_download_until_its_last_waiter_leaves() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = Shelf::new();
        let (done, resume) = shelf.pause_before_return();
        let store = open(temp.path(), shelf.clone()).unwrap();
        let Pick::Fetch(wanted) = store
            .pick(0x8103, 20, &Choice::Newest { latest: false })
            .unwrap()
        else {
            panic!("the store holds no image yet");
        };
        let old = store.queue(&wanted);
        done.recv_timeout(Duration::from_secs(5)).unwrap();
        store.download("iPad13,18", None).unwrap();
        assert!(store.snapshot().images[0].in_use);
        assert!(store.cancel_download(&wanted.id()).is_err());
        drop(old);
        assert!(!store.snapshot().images[0].in_use);
        store.cancel_download(&wanted.id()).unwrap();
        let new = store.queue(&wanted);
        resume.send(()).unwrap();
        until("the new request to publish", || !builds(&store).is_empty());
        assert_eq!(shelf.fetched(), 2);
        drop(new);
        assert_eq!(builds(&store), ["23A340"]);
    }

    #[test]
    fn a_rejected_download_is_not_adopted_on_restart() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = Shelf::new();
        *shelf.served_build.lock().unwrap() = Some("AnotherBuild".into());
        let store = open(temp.path(), shelf).unwrap();
        let error = store
            .obtain(0x8103, 20, &Choice::Newest { latest: false }, |_, _| Ok(()))
            .unwrap_err();
        assert!(format!("{error:#}").contains("AnotherBuild"), "{error:#}");
        assert!(files(&temp.path().join("cache")).is_empty());
        drop(store);
        let mut reopened = None;
        until("the store to reopen", || {
            reopened = open(temp.path(), Shelf::new()).ok();
            reopened.is_some()
        });
        let store = reopened.unwrap();
        store
            .obtain(0x8103, 20, &Choice::Newest { latest: false }, |_, _| Ok(()))
            .unwrap();
        assert_eq!(builds(&store), ["23A340"]);
    }

    #[test]
    fn a_failed_fetch_ends_the_wait_with_its_reason_and_is_tried_again_when_asked() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = Shelf::new();
        *shelf.fail.lock().unwrap() = Some("no route".into());
        let store = open(temp.path(), shelf.clone()).unwrap();
        let error = store
            .obtain(0x8103, 20, &Choice::Newest { latest: false }, |_, _| Ok(()))
            .unwrap_err();
        assert!(format!("{error:#}").contains("no route"), "{error:#}");
        let images = store.snapshot().images;
        assert!(!images[0].ready && images[0].error.as_deref() == Some("no route"));
        *shelf.fail.lock().unwrap() = None;
        store
            .obtain(0x8103, 20, &Choice::Newest { latest: false }, |_, _| Ok(()))
            .unwrap();
        assert_eq!(shelf.fetched(), 2);
        shelf.sign("Macmini9,1", &[]);
        assert!(
            store
                .obtain(0x8103, 34, &Choice::Newest { latest: false }, |_, _| Ok(()))
                .is_err()
        );
        assert_eq!(shelf.fetched(), 2);
    }

    #[test]
    fn a_failed_download_ends_every_wait_on_it_until_it_is_asked_for_again() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = Shelf::new();
        *shelf.fail.lock().unwrap() = Some("no route".into());
        let store = open(temp.path(), shelf.clone()).unwrap();
        let wanted: Vec<Wanted> = (0..2)
            .map(|_| {
                match store
                    .pick(0x8103, 20, &Choice::Newest { latest: false })
                    .unwrap()
                {
                    Pick::Fetch(wanted) => wanted,
                    Pick::Held(_) => panic!("the store holds no image yet"),
                }
            })
            .collect();
        assert_eq!(wanted[0].id(), wanted[1].id());
        let settle = |wanted: &Wanted| {
            let mut seen = store.0.changes.count();
            while matches!(store.poll(wanted), Ok(Poll::Coming(_))) {
                seen = store.0.changes.wait(seen, None);
            }
        };
        let first = store.queue(&wanted[0]);
        settle(&wanted[0]);
        for wanted in &wanted {
            let error = store.poll(wanted).err().unwrap();
            assert!(format!("{error:#}").contains("no route"), "{error:#}");
        }
        assert_eq!(shelf.fetched(), 1);
        *shelf.fail.lock().unwrap() = None;
        let second = store.queue(&wanted[1]);
        settle(&wanted[1]);
        for wanted in &wanted {
            assert!(matches!(store.poll(wanted), Ok(Poll::Ready(_))));
        }
        assert_eq!(shelf.fetched(), 2);
        drop((first, second));
    }

    #[test]
    fn an_unlisted_build_is_used_until_a_signed_release_catches_up() {
        for public in ["26.10", "26.11"] {
            let temp = tempfile::tempdir().unwrap();
            let shelf = Shelf::new();
            shelf.release("Macmini9,1", "26.9", "25H1");
            let store = open(temp.path(), shelf.clone()).unwrap();
            let local = temp.path().join("Mini.ipsw");
            archive(&local, "26.10.0", "25J1a", &["Macmini9,1"]);
            let beta = import(&store, &local).unwrap();
            assert_eq!(store.offer(0x8103, 34).held.unwrap().build, "25J1a");
            assert_eq!(
                store
                    .obtain(0x8103, 34, &Choice::Newest { latest: false }, |_, _| bail!(
                        "waited"
                    ))
                    .unwrap()
                    .path(),
                beta.path()
            );
            shelf.release("Macmini9,1", public, "25J10");
            relist(&store);
            assert!(store.offer(0x8103, 34).held.is_none());
            assert_eq!(
                store
                    .obtain(0x8103, 34, &Choice::Newest { latest: false }, |_, _| Ok(()))
                    .unwrap()
                    .build_version,
                "25J10"
            );
            assert!(!beta.path().exists());
            assert_eq!(shelf.fetched(), 1);
        }
    }

    #[test]
    fn a_signed_local_image_can_be_used_and_removed() {
        let temp = tempfile::tempdir().unwrap();
        let local = temp.path().join("Mini.ipsw");
        archive(&local, "25.0", "24A1", &["Macmini9,1"]);
        let shelf = Shelf::new();
        shelf.sign("Macmini9,1", &[("26.0", "25A354"), ("25.0", "24A1")]);
        let store = open(&temp.path().join("store"), shelf.clone()).unwrap();
        let added = import(&store, &local).unwrap();
        assert_eq!(import(&store, &local).unwrap().path(), added.path());
        assert!(added.path().starts_with(temp.path().join("store/cache")));
        let image = store
            .obtain(0x8103, 34, &Choice::Newest { latest: false }, |_, _| {
                bail!("waited")
            })
            .unwrap();
        assert_eq!(image.build_version, "24A1");
        let newest = store
            .obtain(0x8103, 34, &Choice::Newest { latest: true }, |_, _| Ok(()))
            .unwrap();
        assert_eq!(newest.build_version, "25A354");
        assert!(added.path().exists());
        let id = image.id.clone();

        assert!(
            store
                .remove(&id)
                .unwrap_err()
                .to_string()
                .contains("using this image")
        );
        assert!(added.path().exists());
        drop(image);
        assert!(added.path().exists());
        store.remove(&id).unwrap();
        assert!(!added.path().exists());
        assert!(store.remove(&id).is_err());
        assert_eq!(builds(&store), ["25A354"]);
    }

    #[test]
    fn an_image_wanted_again_while_it_waits_for_its_removal_stays() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = Shelf::new();
        let store = open(temp.path(), shelf.clone()).unwrap();
        let image = store
            .obtain(0x8103, 34, &Choice::Newest { latest: false }, |_, _| Ok(()))
            .unwrap();
        let path = image.path().to_owned();
        let lapse = || {
            shelf.release("Macmini9,1", "26.1", "25B78");
            relist(&store);
            assert!(matches!(
                store
                    .pick(0x8103, 34, &Choice::Newest { latest: false })
                    .unwrap(),
                Pick::Fetch(_)
            ));
            assert!(store.snapshot().images.is_empty());
            shelf.release("Macmini9,1", "26.0", "25A354");
            relist(&store);
        };
        lapse();
        store.download("Macmini9,1", None).unwrap();
        assert_eq!(builds(&store), ["25A354"]);
        drop(image);
        assert!(path.is_file());
        assert_eq!(builds(&store), ["25A354"]);
        let lease = store
            .obtain(0x8103, 34, &Choice::Newest { latest: false }, |_, _| {
                bail!("waited")
            })
            .unwrap();
        lapse();
        let again = store
            .obtain(0x8103, 34, &Choice::Newest { latest: false }, |_, _| {
                bail!("waited")
            })
            .unwrap();
        assert_eq!(again.path(), path);
        drop(lease);
        assert!(path.is_file());
        assert_eq!(builds(&store), ["25A354"]);
        assert_eq!(shelf.fetched(), 1);
    }
}
