//! What the history can hold.

use std::{borrow::Cow, error::Error, fmt, io, process::ExitStatus, time::Duration};

use iasis_api::{Operation, Speed, StepKind, StepState};
use iasis_protocol::{
    AppleMode, Build, CommandResult, DebugActions, HostRp, Link, Milli, Orientation, Port,
    PortAction, PortError, PortState, Supply,
};
use nusb::transfer::TransferError;

/// A value approved for diagnostic reports.
///
/// Implement this only for text fixed at compile time, numbers of 32 bits or less, enums
/// without free text, and identifiers that parse in an exact form. ECIDs and serials are
/// 64-bit, so leave out 64-bit numbers. Never implement it for `String`, `&str`, a path or an
/// error. [`Reason`] says what an error can show.
pub(crate) trait Shareable {
    fn show(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result;
}

pub(crate) struct Shown<'a, T: ?Sized>(pub &'a T);

impl<T: Shareable + ?Sized> fmt::Display for Shown<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.show(f)
    }
}

macro_rules! displayed {
    ($($kind:ty),+ $(,)?) => {$(
        impl Shareable for $kind {
            fn show(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(self, f)
            }
        }
    )+};
}

displayed!(
    &'static str,
    u8,
    u16,
    u32,
    i32,
    Build,
    CommandResult,
    DebugActions,
    HostRp,
    Link,
    Milli,
    Operation,
    Orientation,
    PortAction,
    PortError,
    PortState,
    Reason,
    Speed,
    StepKind,
    StepState,
    Supply,
    Token,
    crate::restore::RestoreState,
);

impl Shareable for AppleMode {
    fn show(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(crate::identity::mode_name(*self))
    }
}

impl Shareable for Port {
    fn show(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "port {}", self.number())
    }
}

impl Shareable for bool {
    fn show(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if *self { "yes" } else { "no" })
    }
}

/// A register value.
pub(crate) struct Hex(pub u32);

impl Shareable for Hex {
    fn show(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:#x}", self.0)
    }
}

impl Shareable for Duration {
    fn show(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:.3} s", self.as_secs_f64())
    }
}

impl<T: Shareable> Shareable for Option<T> {
    fn show(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Some(value) => value.show(f),
            None => f.write_str("unknown"),
        }
    }
}

/// A made-up name for a hub or device. See [`super::hub`] and [`super::device`].
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct Label {
    kind: &'static str,
    digest: [u8; 3],
}

impl Label {
    pub(super) fn from_digest(kind: &'static str, digest: [u8; 3]) -> Self {
        Self { kind, digest }
    }
}

impl Shareable for Label {
    fn show(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c] = self.digest;
        write!(f, "{} {a:02x}{b:02x}{c:02x}", self.kind)
    }
}

/// An identifier that parsed in its exact form, so nothing else can pass as one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Token(String);

impl Token {
    fn checked(text: &str, valid: bool) -> Option<Self> {
        (valid && !text.is_empty()).then(|| Self(text.into()))
    }

    /// A model identifier, such as `Mac17,3`.
    pub(crate) fn model(text: &str) -> Option<Self> {
        let number = text.trim_start_matches(|c: char| c.is_ascii_alphabetic());
        let family = text.len() - number.len();
        let valid = (1..=14).contains(&family)
            && number
                .split_once(',')
                .is_some_and(|(major, minor)| digits(major, 3) && digits(minor, 3));
        Self::checked(text, valid)
    }

    /// An OS or kernel version, such as `27.2.1` or `10.0.26100`. It has at most 3 parts,
    /// which an IPv4 address never does.
    pub(crate) fn version(text: &str) -> Option<Self> {
        let parts = || text.split('.');
        let valid = parts().count() <= 3 && parts().all(|part| digits(part, 5));
        Self::checked(text, valid)
    }

    /// An Apple build number, such as `26B131` or `26C5047e`.
    pub(crate) fn build(text: &str) -> Option<Self> {
        let valid = text
            .split_once(|c: char| c.is_ascii_uppercase())
            .is_some_and(|(major, rest)| {
                let minor = rest.strip_suffix(|c: char| c.is_ascii_lowercase());
                digits(major, 2) && digits(minor.unwrap_or(rest), 4)
            });
        Self::checked(text, valid)
    }

    /// An Apple error domain, such as `MCCloudConfigErrorDomain`.
    pub(crate) fn domain(text: &str) -> Option<Self> {
        let valid = text.len() <= 60
            && text.ends_with("ErrorDomain")
            && text.bytes().all(|b| b.is_ascii_alphabetic() || b == b'.');
        Self::checked(text, valid)
    }

    /// A C function or checkpoint name, such as `update_NAND_firmware`. Serials, ECIDs and
    /// addresses have no underscores.
    pub(crate) fn symbol(text: &str) -> Option<Self> {
        let longest = text
            .split(|c: char| !c.is_ascii_digit())
            .map(str::len)
            .max();
        let valid = text.len() <= 60
            && text.starts_with(|c: char| c.is_ascii_lowercase())
            && text.split('_').count() > 1
            && text.split('_').all(|word| !word.is_empty())
            && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && longest <= Some(3);
        Self::checked(text, valid)
    }
}

impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn digits(text: &str, most: usize) -> bool {
    (1..=most).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// A USB device without its strings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct UsbDevice {
    pub vendor: u16,
    pub product: u16,
    pub speed: Speed,
    pub mode: Option<AppleMode>,
}

impl Shareable for UsbDevice {
    fn show(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04x}:{:04x}", self.vendor, self.product)?;
        match &self.mode {
            // A booted iPad can use the restore OS's product ID.
            Some(AppleMode::Restore) => f.write_str(" restore or booted")?,
            Some(mode) => write!(f, " {}", Shown(mode))?,
            None => {}
        }
        write!(f, ", {}", self.speed)
    }
}

/// Make a [`Reason`] from text fixed at compile time and [`Shareable`] values.
macro_rules! reason {
    ($text:literal $(, $value:expr)* $(,)?) => {
        $crate::history::Reason::checked(
            format_args!(concat!($text) $(, $crate::history::Shown(&$value))*),
        )
    };
}
pub(crate) use reason;

/// Make an error whose message has private values. The history shows the message without
/// them.
macro_rules! private {
    ($text:literal $(, $value:expr)* $(,)?) => {
        $crate::history::Explained::new(
            $crate::history::Reason::redacted($text),
            format!($text $(, $value)*),
        )
    };
}
pub(crate) use private;

/// What the history can say about an error. It's made from text fixed at compile time,
/// [`Shareable`] values, and text that an error's type or code decides. It can also be an
/// error itself, with the same message.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("{0}")]
pub(crate) struct Reason(Cow<'static, str>);

impl Default for Reason {
    fn default() -> Self {
        "unrecognised error, see the system log".into()
    }
}

impl From<&'static str> for Reason {
    fn from(text: &'static str) -> Self {
        Self(text.into())
    }
}

impl From<&anyhow::Error> for Reason {
    fn from(error: &anyhow::Error) -> Self {
        // `bail!` and `context` keep text without values as `&'static str`. Text with values
        // becomes a `String`, so it can't match.
        let text = error
            .downcast_ref::<&'static str>()
            .map(|text| (*text).into());
        let explained = error.downcast_ref::<Explained>();
        let fixed = [
            text,
            explained.map(|explained| explained.reason.0.clone()),
            error.downcast_ref::<Self>().map(|reason| reason.0.clone()),
            crate::post_restore::fixed_text(error).map(Cow::Borrowed),
        ];
        Self::chain(fixed.into_iter().flatten(), error.chain())
    }
}

impl Reason {
    /// Use [`reason!`], which checks each value.
    pub(crate) fn checked(text: fmt::Arguments<'_>) -> Self {
        Self(text.to_string().into())
    }

    /// Use [`private!`]. It replaces each value in the message's format.
    pub(crate) fn redacted(format: &'static str) -> Self {
        let mut text = String::new();
        let mut rest = format;
        while let Some((before, after)) = rest.split_once('{') {
            text += before;
            text += REDACTED;
            rest = after.split_once('}').map_or("", |(_, rest)| rest);
        }
        Self((text + rest).into())
    }

    pub(crate) fn of(error: &(dyn Error + 'static)) -> Self {
        let mut next = Some(error);
        let chain = std::iter::from_fn(|| {
            let error = next?;
            next = error.source();
            Some(error)
        });
        Self::chain(std::iter::empty(), chain)
    }

    pub(crate) fn list(reasons: impl IntoIterator<Item = Self>) -> Self {
        let reasons: Vec<_> = reasons.into_iter().map(|reason| reason.0).collect();
        Self(reasons.join(", ").into())
    }

    fn chain<'a>(
        fixed: impl Iterator<Item = Cow<'static, str>>,
        errors: impl Iterator<Item = &'a (dyn Error + 'static)>,
    ) -> Self {
        let mut parts: Vec<_> = fixed.chain(errors.filter_map(cause)).collect();
        parts.dedup();
        match parts.is_empty() {
            true => Self::default(),
            false => Self(parts.join(": ").into()),
        }
    }
}

/// Stands for a value that could identify something.
pub(crate) const REDACTED: &str = "<redacted>";

/// A message for the person, with the reason the history can show.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("{message}")]
pub(crate) struct Explained {
    reason: Reason,
    message: String,
    /// Nothing failed. It was stopped before it changed anything.
    pub cancelled: bool,
}

impl Explained {
    pub(crate) fn new(reason: impl Into<Reason>, message: String) -> Self {
        Self {
            reason: reason.into(),
            message,
            cancelled: false,
        }
    }

    pub(crate) fn reason(&self) -> &Reason {
        &self.reason
    }
}

impl From<Reason> for Explained {
    fn from(reason: Reason) -> Self {
        let message = reason.to_string();
        Self::new(reason, message)
    }
}

impl From<&'static str> for Explained {
    fn from(text: &'static str) -> Self {
        Reason::from(text).into()
    }
}

/// What an error's type and code say. Nothing else about the error reaches the history.
fn cause(error: &(dyn Error + 'static)) -> Option<Cow<'static, str>> {
    if let Some(Reason(text)) = error.downcast_ref() {
        return Some(text.clone());
    }
    if let Some(Explained { reason, .. }) = error.downcast_ref() {
        return Some(reason.0.clone());
    }
    if let Some(error) = error.downcast_ref::<TransferError>() {
        return Some(match error {
            TransferError::Cancelled => "USB transfer cancelled or timed out".into(),
            TransferError::Stall => format!("USB transfer {STALLED}").into(),
            TransferError::Unknown(code) => format!("USB transfer: {}", os_text(*code)).into(),
            // The rest of nusb's messages are fixed text.
            error => format!("USB transfer: {error}").into(),
        });
    }
    if let Some(error) = error.downcast_ref::<nusb::Error>() {
        // nusb makes this from fixed text and the code.
        return Some(match error.os_error() {
            Some(code) => format!("{error}, {}", os_text(code)).into(),
            None => error.to_string().into(),
        });
    }
    if let Some(error) = error.downcast_ref::<crate::Error>() {
        return match error {
            crate::Error::Usb(_) | crate::Error::Transfer(_) => None,
            // The rest are fixed text and enums.
            error => Some(error.to_string().into()),
        };
    }
    if let Some(error) = error.downcast_ref::<crate::topology::Error>() {
        let fixed = matches!(error, crate::topology::Error::InvalidManagementTopology);
        return fixed.then(|| error.to_string().into());
    }
    if let Some(error) = error.downcast_ref::<restorekit::Error>() {
        return restorekit(error);
    }
    if let Some(error) = error.downcast_ref::<reqwest::Error>() {
        // Its message can hold a URL.
        return Some(match error.status() {
            Some(status) => format!("HTTP {status}").into(),
            None if error.is_timeout() => "HTTP request timed out".into(),
            None if error.is_connect() => "HTTP connection failed".into(),
            None => "HTTP request failed".into(),
        });
    }
    if let Some(error) = error.downcast_ref::<zip::result::ZipError>() {
        use zip::result::ZipError;
        return match error {
            ZipError::Io(_) => None,
            ZipError::FileNotFound => Some("missing from the ZIP archive".into()),
            ZipError::InvalidArchive(_) => Some("invalid ZIP archive".into()),
            ZipError::UnsupportedArchive(text) => {
                Some(format!("unsupported ZIP archive: {text}").into())
            }
            _ => Some("the ZIP archive can't be read".into()),
        };
    }
    let error = error.downcast_ref::<io::Error>()?;
    match (error.raw_os_error(), error.get_ref(), error.kind()) {
        (Some(code), ..) => Some(io::Error::from_raw_os_error(code).to_string().into()),
        // Its source skips the error inside it.
        (None, Some(inner), kind) => cause(inner).or_else(|| io_text(kind)),
        (None, None, kind) => io_text(kind),
    }
}

fn io_text(kind: io::ErrorKind) -> Option<Cow<'static, str>> {
    (kind != io::ErrorKind::Other).then(|| kind.to_string().into())
}

/// What macOS calls an IOKit error code.
#[cfg(target_os = "macos")]
pub(crate) fn os_error(code: u32) -> Reason {
    Reason(os_text(code).into())
}

/// What this computer's OS calls a USB error code.
fn os_text(code: u32) -> String {
    #[cfg(target_os = "macos")]
    {
        // IOKit's codes aren't errno values.
        unsafe extern "C" {
            fn mach_error_string(code: i32) -> *const std::ffi::c_char;
        }
        // SAFETY: it returns static text for every code.
        let text = unsafe { std::ffi::CStr::from_ptr(mach_error_string(code as i32)) };
        format!("{} ({code:#010x})", text.to_string_lossy())
    }
    #[cfg(not(target_os = "macos"))]
    io::Error::from_raw_os_error(code as i32).to_string()
}

/// Most variants have several causes, so each text covers all of them.
fn restorekit(error: &restorekit::Error) -> Option<Cow<'static, str>> {
    use restorekit::Error;
    Some(match error {
        Error::RestoreInProgress(_) => "another restore of this device is running".into(),
        Error::EcidNotFound(_) | Error::EcidNotConnected(_) => "the device wasn't found".into(),
        Error::Usb(_) => "RestoreKit USB error".into(),
        Error::UsbPermission(_) => "no permission to use the USB device".into(),
        Error::KisUnreadable => "the Mac's identity couldn't be read in Debug USB DFU".into(),
        Error::UsbmuxdFailed(_) => "usbmuxd couldn't be started or shared".into(),
        Error::UsbmuxdUnreachable => "usbmuxd couldn't be reached".into(),
        Error::RunningDeviceNotFound(_) => {
            "the running device wasn't found or couldn't be opened".into()
        }
        Error::DeviceLocked => "the device is locked".into(),
        Error::TrustPending => "the device is asking to trust this computer".into(),
        Error::TrustDenied => "the device declined to trust this computer".into(),
        Error::RecoveryExit(_) => "the device couldn't be booted out of recovery".into(),
        Error::Lockdown { code, .. } => lockdown_error(*code).0,
        Error::SupervisionIdentity(_) => {
            "the supervision identity or its password wasn't accepted".into()
        }
        Error::DriverInstall(_) => "WinUSB couldn't be set up".into(),
        // RestoreKit uses -1 for its own failures too.
        Error::RestoreFailed { status, .. } => {
            format!("the restore failed with status {status}").into()
        }
        Error::DeviceReportedFailure { status, .. } => device_status(status.0).0,
        Error::NoFinalStatus => NO_FINAL_STATUS.into(),
        Error::FirmwareResolution(_) => "firmware resolution failed".into(),
        Error::NoFirmwareFound { .. } => "no matching firmware was found".into(),
        Error::Download(_) => "the download failed".into(),
        Error::ChecksumMismatch { .. } => "the file's checksum doesn't match".into(),
        Error::Io(_) | Error::Http(_) => return None,
        _ => "another RestoreKit error".into(),
    })
}

/// nusb reports Windows' general failure code as a stall.
pub(crate) const STALLED: &str = if cfg!(windows) {
    "stalled or failed (Windows error 31)"
} else {
    "stalled"
};

/// How a child process ended.
pub(crate) fn exit_status(status: ExitStatus) -> Reason {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return reason!("ended by signal {}", signal);
    }
    match status.code() {
        Some(code) => reason!("exited with code {}", code),
        None => "ended".into(),
    }
}

pub(crate) const NO_FINAL_STATUS: &str = "the restore ended without the device's final status";

/// libimobiledevice's text for a lockdown error code.
pub(crate) fn lockdown_error(code: i32) -> Reason {
    // SAFETY: it returns static text for every code.
    let text: &'static std::ffi::CStr =
        unsafe { std::ffi::CStr::from_ptr(restorekit_sys::lockdownd_strerror(code)) };
    reason!(
        "{} (lockdown error {})",
        text.to_str().unwrap_or("unknown"),
        code
    )
}

/// The final status a device gave. Apple's codes are signed.
pub(crate) fn device_status(status: u64) -> Reason {
    match (
        i32::try_from(status as i64),
        restorekit::DeviceStatus(status).name(),
    ) {
        (Ok(code), Some(name)) => reason!("device status {}, {}", code, name),
        (Ok(code), None) => reason!("device status {}", code),
        (Err(_), _) => "the device sent an unknown final status".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Context, anyhow, bail};

    #[test]
    fn only_exact_identifiers_become_tokens() {
        let shown = |token: Option<Token>| token.map(|token| token.to_string());
        for text in [
            "Mac17,3",
            "iPhone14,6",
            "MacBookAir10,1",
            "AudioAccessory5,1",
        ] {
            assert_eq!(shown(Token::model(text)).as_deref(), Some(text));
        }
        for text in ["27", "27.2.1", "0.1.0"] {
            assert_eq!(shown(Token::version(text)).as_deref(), Some(text));
        }
        for text in ["26B131", "26C5047e", "8A293"] {
            assert_eq!(shown(Token::build(text)).as_deref(), Some(text));
        }
        for text in ["MCCloudConfigErrorDomain", "NSURLErrorDomain"] {
            assert_eq!(shown(Token::domain(text)).as_deref(), Some(text));
        }
        for text in ["asr_send_payload", "update_NAND_firmware", "update_PS190"] {
            assert_eq!(shown(Token::symbol(text)).as_deref(), Some(text));
        }
        for text in [
            "",
            "FVFXJ0ABCDEF",
            "C02ABCDEFGHJ",
            "00008140-001A2B3C4D5E6F70",
            "001a2b3c4d5e6f70",
            "someones-macbook.local",
            "192.0.2.10",
            "/Users/someone/Mac17,3",
            "Mac17,3 for Someone",
            "someone@example.com",
            "Mac17,3\n2026",
            "ABCDEFGHIJKLMNOPQRSTUVWXYZ1,2",
            "a4:83:e7:12:34:56",
            "ecid_7365887390543728",
            "_someone",
        ] {
            for token in [Token::model, Token::build, Token::domain, Token::symbol] {
                assert_eq!(shown(token(text)), None, "{text}");
            }
        }
        for text in [
            "",
            "27.",
            "27.2.1.0",
            "198.51.100.20",
            "123456.1",
            "27.2b",
            "fe80::1",
        ] {
            assert_eq!(shown(Token::version(text)), None, "{text}");
        }
    }

    const SECRETS: [&str; 5] = [
        "001a2b3c4d5e6f70",
        "FVFXJ0ABCDEF",
        "/Users/someone",
        "someone@example.com",
        "a4:83:e7:12:34:56",
    ];

    fn shown(error: impl Into<anyhow::Error>) -> String {
        Reason::from(&error.into()).to_string()
    }

    #[test]
    fn an_error_never_shows_text_made_while_running() {
        for secret in SECRETS {
            for error in [
                anyhow!("no device with ECID {secret}"),
                anyhow!(secret.to_owned()),
                anyhow::Error::msg(secret.to_owned()).context(format!("on {secret}")),
                io::Error::other(secret).into(),
                io::Error::new(io::ErrorKind::NotFound, secret).into(),
                anyhow::Error::new(restorekit::Error::Usb(secret.into())),
                anyhow::Error::new(restorekit::Error::Lockdown {
                    code: -5,
                    message: secret.into(),
                }),
                anyhow::Error::new(restorekit::Error::RestoreFailed {
                    status: -11,
                    log_tail: secret.into(),
                })
                .context("starting the restore"),
                Explained::new("another device is on the port", secret.into()).into(),
                private!("no device with ECID {secret}").into(),
            ] {
                let text = shown(error);
                assert!(!text.contains(secret), "{text}");
            }
        }
        assert_eq!(shown(anyhow!("port {}", 3)), Reason::default().to_string());
    }

    #[test]
    fn an_error_shows_its_fixed_text_and_every_cause_it_can_name() {
        assert_eq!(shown(anyhow!("the hub restarted")), "the hub restarted");
        let literal = || -> anyhow::Result<()> { bail!("no ports selected") };
        assert_eq!(shown(literal().unwrap_err()), "no ports selected");
        let (path, number) = (SECRETS[2], 3);
        assert_eq!(
            shown(private!("copying {path} to port {}", number)),
            "copying <redacted> to port <redacted>"
        );
        assert_eq!(shown(reason!("HTTP status {}", 403_u16)), "HTTP status 403");
        assert_eq!(
            Reason::list([reason!("code {}", 1_u8), reason!("code {}", 2_u8)]).to_string(),
            "code 1, code 2"
        );
        assert_eq!(
            shown(
                anyhow::Error::new(restorekit::Error::RestoreFailed {
                    status: -11,
                    log_tail: String::new(),
                })
                .context("starting the restore")
            ),
            "starting the restore: the restore failed with status -11"
        );
        assert_eq!(
            shown(crate::Error::Transfer(TransferError::Stall)),
            format!("USB transfer {STALLED}")
        );
        let refused = io::Error::from_raw_os_error(13);
        let text = refused.to_string();
        let refused = Err::<(), _>(refused).context("opening the file");
        assert_eq!(
            shown(refused.unwrap_err()),
            format!("opening the file: {text}")
        );
        // An error inside an I/O error isn't its source.
        assert_eq!(
            shown(io::Error::from(TransferError::Disconnected)),
            "USB transfer: device disconnected"
        );
        let ioreg = io::Error::other(reason!("IOKit failed: {}", Hex(0xe000_02c0)));
        assert_eq!(
            shown(crate::topology::Error::from(ioreg)),
            "IOKit failed: 0xe00002c0"
        );
    }

    #[test]
    fn error_codes_have_names() {
        let (lockdown, status) = (lockdown_error(-3), device_status(27));
        assert!(lockdown.to_string().ends_with(" (lockdown error -3)"));
        assert_eq!(
            status.to_string(),
            "device status 27, Failed to mount filesystems"
        );
        assert_eq!(device_status(u64::MAX - 1).to_string(), "device status -2");
        assert_eq!(
            device_status(0x001a_2b3c_4d5e_6f70).to_string(),
            "the device sent an unknown final status"
        );
        #[cfg(target_os = "macos")]
        assert_eq!(
            os_text(0xe000_02c5),
            "(iokit/common) exclusive access and device already open (0xe00002c5)"
        );
    }
}
