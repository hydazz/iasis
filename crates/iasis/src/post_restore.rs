//! iPhone and iPad setup over USB.

mod activation;
mod enrollment;

use std::{
    cell::Cell,
    collections::BTreeSet,
    ffi::{CStr, CString, c_char, c_int, c_void},
    ptr, thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use iasis_api::{
    PairingPrompt, SetupAction, SetupLanguage, SetupOptions, StepKind, StepState, SystemVersion,
};
use restorekit_sys as sys;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct Unconfirmed(&'static str);

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct OnDevice(&'static str);

/// Only the device response or action belongs on the operation. The job log has the context.
pub(crate) fn message(error: &anyhow::Error) -> String {
    if let Some(action) = error.downcast_ref::<OnDevice>() {
        return action.to_string();
    }
    if let Some(reason) = error.downcast_ref::<Unconfirmed>() {
        return reason.to_string();
    }
    format!("{error:#}")
}

pub(crate) fn error_state(error: &anyhow::Error) -> StepState {
    if error.is::<OnDevice>() {
        return StepState::OnDevice;
    }
    if error.is::<Unconfirmed>() {
        StepState::Unconfirmed
    } else {
        StepState::Failed
    }
}

const INTERNATIONAL: &CStr = c"com.apple.international";
/// Setup Assistant's record of the values it accepted over USB.
const LANGUAGE: &CStr = c"LockdownSetLanguage";
const LOCALE: &CStr = c"LockdownSetLocale";

pub(crate) fn validate(setup: &SetupOptions) -> Result<()> {
    let region = &setup.region;
    for (name, value) in [("language", &region.language), ("locale", &region.locale)] {
        ensure!(
            value.len() >= 2
                && value != "POSIX"
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
            "invalid {name}: {value}"
        );
    }
    Ok(())
}

type Handle = *mut c_void;

// These functions live in the libimobiledevice and libplist that RestoreKit links.
unsafe extern "C" {
    fn lockdownd_start_service(
        client: sys::lockdownd_client_t,
        name: *const c_char,
        service: *mut Handle,
    ) -> c_int;
    fn lockdownd_service_descriptor_free(service: Handle) -> c_int;
    fn plist_to_xml(node: sys::plist_t, data: *mut *mut c_char, length: *mut u32) -> c_int;
    fn lockdownd_set_value(
        client: sys::lockdownd_client_t,
        domain: *const c_char,
        key: *const c_char,
        value: sys::plist_t,
    ) -> c_int;
    fn plist_new_string(value: *const c_char) -> sys::plist_t;
    fn plist_get_bool_val(node: sys::plist_t, value: *mut u8);
    fn plist_array_get_size(array: sys::plist_t) -> u32;
    fn plist_array_get_item(array: sys::plist_t, index: u32) -> sys::plist_t;
}

pub(crate) struct Session<'a>(&'a restorekit::recovery::PairedSession<'a>);

struct Plist(sys::plist_t);

impl Drop for Plist {
    fn drop(&mut self) {
        unsafe { sys::plist_free(self.0) };
    }
}

fn check(code: c_int) -> Result<()> {
    let interaction = match code {
        sys::LOCKDOWN_E_PASSWORD_PROTECTED => Some("Unlock the device to continue setup."),
        sys::LOCKDOWN_E_USER_DENIED_PAIRING | sys::LOCKDOWN_E_PAIRING_DIALOG_RESPONSE_PENDING => {
            Some("Pair the device with this host to continue setup.")
        }
        _ => None,
    };
    if let Some(reason) = interaction {
        return Err(anyhow::anyhow!("lockdown error {code}").context(OnDevice(reason)));
    }
    ensure!(
        code == sys::LOCKDOWN_E_SUCCESS,
        "{} (lockdown error {code})",
        unsafe { CStr::from_ptr(sys::lockdownd_strerror(code)) }.to_string_lossy()
    );
    Ok(())
}

impl Session<'_> {
    fn service(
        &self,
        name: &CStr,
        connect: unsafe extern "C" fn(sys::idevice_t, Handle, *mut Handle) -> c_int,
    ) -> Result<Handle> {
        let mut descriptor = ptr::null_mut();
        check(unsafe {
            lockdownd_start_service(self.0.lockdown_ptr().cast(), name.as_ptr(), &mut descriptor)
        })
        .inspect_err(|error| log::warn!("Opening {}: {error:#}", name.to_string_lossy()))?;
        let mut client = ptr::null_mut();
        let code = unsafe {
            let code = connect(self.0.idevice_ptr().cast(), descriptor, &mut client);
            lockdownd_service_descriptor_free(descriptor);
            code
        };
        ensure!(
            code == 0,
            "could not connect to {} ({code})",
            name.to_string_lossy()
        );
        Ok(client)
    }

    fn get(&self, domain: Option<&CStr>, key: Option<&CStr>) -> Result<Plist> {
        let mut node = Plist(ptr::null_mut());
        check(unsafe {
            sys::lockdownd_get_value(
                self.0.lockdown_ptr().cast(),
                domain.map_or(ptr::null(), CStr::as_ptr),
                key.map_or(ptr::null(), CStr::as_ptr),
                &mut node.0,
            )
        })?;
        ensure!(
            !node.0.is_null(),
            "the device did not return {}",
            key.or(domain)
                .unwrap_or(c"lockdown values")
                .to_string_lossy()
        );
        Ok(node)
    }

    fn buddy(&self) -> Result<Plist> {
        let state = self.get(Some(c"com.apple.PurpleBuddy"), None)?;
        ensure!(
            unsafe { sys::plist_get_node_type(state.0) } == sys::PLIST_DICT,
            "the device did not report its setup preferences"
        );
        Ok(state)
    }

    fn international(&self, key: &CStr) -> Result<Plist> {
        self.get(Some(INTERNATIONAL), Some(key))
    }

    fn set(&self, key: &CStr, value: &CStr) -> Result<()> {
        let node = unsafe { plist_new_string(value.as_ptr()) };
        ensure!(!node.is_null(), "could not allocate a plist string");
        // lockdownd_set_value takes ownership through its request dictionary.
        check(unsafe {
            lockdownd_set_value(
                self.0.lockdown_ptr().cast(),
                INTERNATIONAL.as_ptr(),
                key.as_ptr(),
                node,
            )
        })
        .inspect_err(|error| log::warn!("Setting {}: {error:#}", key.to_string_lossy()))
    }
}

impl Plist {
    fn xml(&self) -> Result<Vec<u8>> {
        let mut data = ptr::null_mut();
        let mut len = 0;
        ensure!(
            !self.0.is_null()
                && unsafe { plist_to_xml(self.0, &mut data, &mut len) } == 0
                && !data.is_null(),
            "the device returned an unreadable plist"
        );
        unsafe {
            let bytes = std::slice::from_raw_parts(data.cast::<u8>(), len as usize).to_vec();
            sys::plist_mem_free(data.cast());
            Ok(bytes)
        }
    }

    fn data(bytes: &[u8]) -> Self {
        Self(unsafe { sys::plist_new_data(bytes.as_ptr().cast(), bytes.len() as u64) })
    }

    fn strings<'a>(fields: impl IntoIterator<Item = (&'a str, &'a str)>) -> Result<Self> {
        let dict = Self(unsafe { sys::plist_new_dict() });
        for (key, value) in fields {
            let key = CString::new(key)?;
            let value = CString::new(value)?;
            unsafe {
                sys::plist_dict_set_item(dict.0, key.as_ptr(), plist_new_string(value.as_ptr()))
            };
        }
        Ok(dict)
    }

    fn setup_finished(&self) -> bool {
        self.flag(c"SetupDone") || self.flag(c"SetupFinishedAllSteps")
    }

    fn prepared_launch(&self) -> bool {
        unsafe {
            !sys::plist_dict_get_item(self.0, c"lastPrepareLaunchSentinel".as_ptr()).is_null()
        }
    }

    fn string(&self) -> Option<String> {
        let string = unsafe { sys::plist_get_string_ptr(self.0, ptr::null_mut()) };
        if string.is_null() {
            return None;
        }
        let value = unsafe { CStr::from_ptr(string) }.to_str().ok()?;
        (!value.is_empty()).then(|| value.to_owned())
    }

    fn needs(&self, acceptance_flag: &CStr) -> bool {
        !self.setup_finished() && !self.flag(acceptance_flag)
    }

    fn flag(&self, key: &CStr) -> bool {
        let mut value = 0;
        unsafe {
            let field = sys::plist_dict_get_item(self.0, key.as_ptr());
            if !field.is_null() {
                plist_get_bool_val(field, &mut value);
            }
        }
        value != 0
    }

    fn contains(&self, value: &CStr) -> bool {
        // The array owns its items and their string storage.
        unsafe {
            (0..plist_array_get_size(self.0))
                .any(|i| matches_string(plist_array_get_item(self.0, i), value))
        }
    }
}

fn matches_string(node: sys::plist_t, value: &CStr) -> bool {
    unsafe {
        let string = sys::plist_get_string_ptr(node, ptr::null_mut());
        !string.is_null() && CStr::from_ptr(string) == value
    }
}

impl Session<'_> {
    fn supported_language(&self, language: &str) -> Result<CString> {
        let languages = self.international(c"SupportedLanguages")?;
        // The host may use a regional tag where iOS offers only the parent language.
        let mut tag = language;
        loop {
            let value = CString::new(tag)?;
            if languages.contains(&value) {
                return Ok(value);
            }
            tag = tag
                .rsplit_once('-')
                .with_context(|| format!("the device does not support language {language}"))?
                .0;
        }
    }

    fn supported_locale(&self, locale: &str) -> Result<CString> {
        let value = CString::new(locale)?;
        ensure!(
            self.international(c"SupportedLocales")?.contains(&value),
            "the device does not support regional format {locale}"
        );
        Ok(value)
    }

    fn effective_language(&self) -> Result<SetupLanguage> {
        let read = |key: &CStr| -> Result<String> {
            self.international(key)?
                .string()
                .with_context(|| format!("missing {}", key.to_string_lossy()))
        };
        Ok(SetupLanguage {
            language: read(c"Language")?,
            locale: read(c"Locale")?,
        })
    }

    fn set_region(&self, settings: &SetupLanguage, buddy: &Plist) -> Result<SetupLanguage> {
        let unconfirmed = || Unconfirmed("The device has not confirmed its language and region.");
        // Validate all outstanding choices before changing either one.
        let language = buddy
            .needs(LANGUAGE)
            .then(|| self.supported_language(&settings.language))
            .transpose()?;
        let locale = buddy
            .needs(LOCALE)
            .then(|| self.supported_locale(&settings.locale))
            .transpose()?;
        for (flag, key, value) in [
            (LANGUAGE, c"Language", language),
            (LOCALE, c"Locale", locale),
        ] {
            if let Some(value) = value
                && self.buddy().with_context(unconfirmed)?.needs(flag)
            {
                self.set(key, &value)?;
            }
        }
        // Setup Assistant records acceptance after lockdown acknowledges the write.
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let buddy = self.buddy().with_context(unconfirmed)?;
            if !buddy.needs(LANGUAGE) && !buddy.needs(LOCALE) {
                return self.effective_language().with_context(unconfirmed);
            }
            if Instant::now() >= deadline {
                return Err(unconfirmed().into());
            }
            thread::sleep(Duration::from_millis(250));
        }
    }
}

/// Each answer is independent. A missing key in a readable Setup Assistant dictionary
/// means iOS hasn't accepted that choice. A missing dictionary tells us nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SetupRead {
    pub serial: Option<String>,
    pub system: Option<SystemVersion>,
    region: Option<bool>,
    activated: Option<bool>,
    enrollment: Option<bool>,
    check: bool,
}

impl SetupRead {
    pub fn action(&self, enroll: bool) -> Option<SetupAction> {
        if self.check {
            return Some(SetupAction::Check);
        }
        // The worker needs Setup Assistant preferences before it can attempt activation,
        // and activation before it can request enrollment.
        if !self.region? || !self.activated? || (enroll && !self.enrollment?) {
            Some(SetupAction::Advance)
        } else {
            Some(SetupAction::Complete)
        }
    }

    pub fn needs_read(&self, enroll: bool) -> bool {
        self.system.is_none() || self.action(enroll) != Some(SetupAction::Complete)
    }

    pub fn finished(&mut self, step: StepKind) {
        self.check = false;
        match step {
            StepKind::SetRegion => self.region = Some(true),
            StepKind::Activate => self.activated = Some(true),
            StepKind::RequestEnrollment => self.enrollment = Some(true),
            _ => unreachable!("not a setup step"),
        }
    }

    fn observe(
        &mut self,
        buddy: Option<&Plist>,
        activated: Option<bool>,
        enrollment_left: impl FnOnce() -> Option<bool>,
    ) {
        self.check = false;
        if buddy.is_some_and(Plist::setup_finished) {
            for step in StepKind::SETUP {
                self.finished(step);
            }
            return;
        }
        self.region = buddy.map(|state| !state.needs(LANGUAGE) && !state.needs(LOCALE));
        self.activated = activated;
        self.enrollment = match activated {
            Some(true) => enrollment_left().map(|left| !left),
            _ => None,
        };
    }
}

/// Discovery never initiates pairing. USB enumeration can precede lockdown. Only let an
/// explicit command check trust once the same device answers over that service.
pub(crate) fn read(
    udid: &str,
    known: &SetupRead,
    enroll: bool,
    reachable: impl FnOnce() -> bool,
) -> SetupRead {
    let existing = || {
        restorekit::recovery::with_existing_session(udid, |paired| {
            let session = Session(paired);
            let text = |key: &CStr| session.get(None, Some(key)).ok()?.string();
            let system = text(c"ProductType")
                .and_then(|kind| crate::images::system(&kind))
                .zip(text(c"ProductVersion"))
                .zip(text(c"BuildVersion"))
                .map(|((os, version), build)| SystemVersion {
                    os: os.to_owned(),
                    version,
                    build,
                });
            let mut read = SetupRead {
                serial: text(c"SerialNumber").or_else(|| known.serial.clone()),
                system: system.or_else(|| known.system.clone()),
                ..Default::default()
            };
            read.observe(
                session.buddy().ok().as_ref(),
                session.activation_state().ok(),
                || {
                    if enroll {
                        enrollment::left(&session)
                    } else {
                        None
                    }
                },
            );
            read
        })
    };
    if let Some(read) = existing() {
        return read;
    }
    // Once lockdown has answered for this attachment, don't enumerate every USB
    // device again on each retry. Some may now be in the middle of restoring.
    if known.check {
        return known.clone();
    }
    let check = reachable();
    if check && let Some(read) = existing() {
        return read;
    }
    SetupRead {
        check,
        serial: known.serial.clone(),
        system: known.system.clone(),
        ..Default::default()
    }
}

pub(crate) fn supports(product_type: &str) -> bool {
    matches!(crate::images::system(product_type), Some("iOS" | "iPadOS"))
}

// Lockdown is available minutes before Hello. Writing the region that early can cause
// "iPad Partially Set Up". Only use the launch marker on a fresh restore, before writes.
fn wait_for_startup(session: &Session, connected: impl Fn() -> Result<bool>) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        let ready = session.buddy()?.prepared_launch();
        ensure!(connected()?, "The selected device or port changed.");
        if ready {
            return Ok(());
        }
        ensure!(
            Instant::now() < deadline,
            "Setup Assistant didn't report startup."
        );
        thread::sleep(Duration::from_secs(1));
    }
}

/// Restoring without Advance Setup never authorises a new pairing.
pub(crate) fn observe_startup(target: impl Fn() -> Result<Option<String>>) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        if let Some(udid) = target()?
            && let Some(result) = restorekit::recovery::with_existing_session(&udid, |paired| {
                wait_for_startup(&Session(paired), || Ok(target()?.as_ref() == Some(&udid)))
            })
        {
            return result;
        }
        ensure!(
            Instant::now() < deadline,
            "Couldn't confirm startup over USB."
        );
        thread::sleep(Duration::from_secs(1));
    }
}

pub(crate) fn advance(
    target: impl Fn() -> Result<Option<u64>>,
    supervision: &crate::supervision::Supervision,
    run: &crate::job::Run,
    done: impl Fn(StepKind),
) -> Result<()> {
    let installed = run.snapshot().installed();
    if !installed {
        run.start();
    }
    let started = Cell::new(!installed);
    let activation = activation::Activation::default();
    let attempt = || {
        with_session(
            &target,
            supervision,
            installed,
            |prompt| run.prompt(prompt),
            |session| {
                if !started.get() {
                    wait_for_startup(session, || Ok(target()? == run.ecid()))?;
                    run.complete();
                    run.start();
                    started.set(true);
                }
                advance_session(session, run, &done, &activation)
            },
        )
    };
    match attempt() {
        // The new session checks the device and its setup again, so accepted
        // steps aren't repeated.
        Err(error) if error.is::<activation::Reopen>() => {
            let ecid = run.ecid().unwrap_or_default();
            log::info!("{ecid:016x}: {error:#}, opening a new session");
            attempt()
        }
        result => result,
    }
}

fn pairing_failure(error: restorekit::Error) -> anyhow::Error {
    match error {
        restorekit::Error::Lockdown { code, message } => {
            anyhow::anyhow!("{message} while pairing (lockdown {code})")
        }
        other => other.into(),
    }
}

/// Recheck the selected device on each pairing attempt. Never retry work inside the session.
pub(crate) fn with_session(
    target: impl Fn() -> Result<Option<u64>>,
    supervision: &crate::supervision::Supervision,
    installed: bool,
    prompt: impl Fn(Option<PairingPrompt>),
    operation: impl Fn(&Session) -> Result<()>,
) -> Result<()> {
    let supervisor = supervision.supervisor()?;
    // Normal USB enumeration can precede lockdown during the first boot after an erase.
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut retries = pairing_retries(installed);
    let mut waiting = None;
    // Discovery probes every connected device. Reopen only the matching UDID
    // while waiting for Trust. RestoreKit checks its ECID inside each session.
    let mut matched: Option<restorekit::recovery::RunningDevice> = None;
    loop {
        let current = target()?;
        if let Some(ecid) = current
            && matched.as_ref().is_none_or(|d| d.ecid != ecid)
        {
            matched = restorekit::recovery::devices()?
                .into_iter()
                .find(|d| d.ecid == ecid);
        }
        if let Some(device) = &matched
            && current == Some(device.ecid)
            && target()? == current
        {
            let ecid = device.ecid;
            ensure!(
                device.product_type.as_deref().is_some_and(supports),
                "Expected an iPhone or iPad"
            );
            match device.with_paired_session(supervisor.as_deref(), |paired| {
                prompt(None);
                ensure!(
                    target()? == Some(ecid),
                    "The selected device or port changed"
                );
                operation(&Session(paired))
            }) {
                Ok(result) => return result,
                Err(error) => {
                    waiting = pairing_prompt(ecid, error, &mut retries)?;
                    prompt(waiting);
                }
            }
        }
        if Instant::now() >= deadline {
            if let Some(prompt) = waiting {
                return Err(OnDevice(match prompt {
                    PairingPrompt::Unlock => "Timed out waiting for the device to be unlocked.",
                    PairingPrompt::Trust => {
                        "Timed out waiting for the device to trust this computer."
                    }
                })
                .into());
            }
            anyhow::bail!("Timed out waiting for the device to connect over USB");
        }
        thread::sleep(Duration::from_secs(1));
    }
}

// A freshly erased device can time out, then fail SSL as it establishes trust.
// Allow each failure once, only while opening the session before setup.
fn pairing_retries(installed: bool) -> BTreeSet<c_int> {
    if installed {
        BTreeSet::from([sys::LOCKDOWN_E_SSL_ERROR, sys::LOCKDOWN_E_RECEIVE_TIMEOUT])
    } else {
        BTreeSet::new()
    }
}

fn pairing_prompt(
    ecid: u64,
    error: restorekit::Error,
    retries: &mut BTreeSet<c_int>,
) -> Result<Option<PairingPrompt>> {
    match error {
        restorekit::Error::DeviceLocked => Ok(Some(PairingPrompt::Unlock)),
        restorekit::Error::TrustPending => Ok(Some(PairingPrompt::Trust)),
        restorekit::Error::TrustDenied => {
            Err(OnDevice("The device declined to trust this computer.").into())
        }
        restorekit::Error::Lockdown { code, .. } if retries.remove(&code) => {
            log::info!("{ecid:016x}: retrying the secure connection after restore: {error}");
            Ok(None)
        }
        other => Err(pairing_failure(other)),
    }
}

/// Call `done` before marking each step complete, so the port never offers a finished step.
fn advance_session(
    session: &Session,
    run: &crate::job::Run,
    done: impl Fn(StepKind),
    activation: &activation::Activation,
) -> Result<()> {
    let buddy = session.buddy()?;
    let plan = run.snapshot();
    let enroll = plan
        .steps
        .iter()
        .any(|s| s.kind == StepKind::RequestEnrollment);
    let finished = buddy.setup_finished();
    let activated = finished || session.activation_state()?;
    let set_region = buddy.needs(LANGUAGE) || buddy.needs(LOCALE);
    let mut skipped = Vec::new();
    if !set_region {
        skipped.push(StepKind::SetRegion);
    }
    if activated {
        skipped.push(StepKind::Activate);
    }
    if finished {
        skipped.push(StepKind::RequestEnrollment);
    }
    for &step in &skipped {
        done(step);
    }
    run.checked_setup(&skipped);

    if set_region {
        let language = plan
            .steps
            .iter()
            .find(|s| s.kind == StepKind::SetRegion)
            .and_then(|s| s.language.as_ref())
            .context("the setup plan is missing its language and region")?;
        run.start();
        let accepted = session.set_region(language, &buddy)?;
        done(StepKind::SetRegion);
        run.applied_language(accepted);
    }
    if !activated {
        run.start();
        session.activate(run.ecid().unwrap_or_default(), activation)?;
        done(StepKind::Activate);
        run.complete();
    }
    if enroll && !finished {
        run.start();
        let requested = enrollment::enroll(session)?;
        done(StepKind::RequestEnrollment);
        if requested {
            run.complete();
        } else {
            run.skip();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_keeps_each_field_once_accepted_and_both_when_finished() {
        let buddy = Plist(unsafe { sys::plist_new_dict() });
        let language = LANGUAGE;
        let locale = LOCALE;
        let set = |key: &CStr, value: bool| unsafe {
            sys::plist_dict_set_item(buddy.0, key.as_ptr(), sys::plist_new_bool(value.into()));
        };
        for (accepted_language, accepted_locale) in
            [(false, false), (true, false), (false, true), (true, true)]
        {
            set(language, accepted_language);
            set(locale, accepted_locale);
            assert_eq!(buddy.needs(language), !accepted_language);
            assert_eq!(buddy.needs(locale), !accepted_locale);
        }
        set(language, false);
        set(locale, false);
        for finished in [c"SetupDone", c"SetupFinishedAllSteps"] {
            set(finished, true);
            assert!(!buddy.needs(language));
            assert!(!buddy.needs(locale));
            set(finished, false);
        }
    }

    #[test]
    fn waiting_for_trust_ends_on_a_refusal() {
        use restorekit::Error;
        let mut retries = pairing_retries(true);
        assert_eq!(
            pairing_prompt(1, Error::DeviceLocked, &mut retries).unwrap(),
            Some(PairingPrompt::Unlock)
        );
        assert_eq!(
            pairing_prompt(1, Error::TrustPending, &mut retries).unwrap(),
            Some(PairingPrompt::Trust)
        );
        let denied = pairing_prompt(1, Error::TrustDenied, &mut retries).unwrap_err();
        assert_eq!(error_state(&denied), StepState::OnDevice);
        assert!(denied.to_string().contains("declined"));
    }

    #[test]
    fn a_fresh_install_can_retry_each_transient_pairing_error_once() {
        let error = |code| restorekit::Error::Lockdown {
            code,
            message: "handshake failed".into(),
        };
        for codes in [[-7, -5], [-5, -7]] {
            let mut retries = pairing_retries(true);
            for code in codes {
                assert_eq!(pairing_prompt(1, error(code), &mut retries).unwrap(), None);
            }
            for code in codes {
                let repeated = pairing_prompt(1, error(code), &mut retries).unwrap_err();
                assert_eq!(error_state(&repeated), StepState::Failed);
            }
        }
        for code in [-5, -7] {
            assert!(pairing_prompt(1, error(code), &mut pairing_retries(false)).is_err());
        }
    }

    #[test]
    fn a_pairing_check_never_implies_that_work_remains() {
        let mut read = SetupRead {
            check: true,
            ..Default::default()
        };
        assert_eq!(read.action(false), Some(SetupAction::Check));
        assert!(read.needs_read(true));
        read.observe(None, None, || unreachable!());
        assert_eq!(read.action(false), None);
        assert!(read.needs_read(true));

        let buddy = Plist(unsafe { sys::plist_new_dict() });
        unsafe {
            sys::plist_dict_set_item(
                buddy.0,
                c"SetupFinishedAllSteps".as_ptr(),
                sys::plist_new_bool(1),
            );
        }
        read.observe(Some(&buddy), None, || unreachable!());
        assert_eq!(read.action(true), Some(SetupAction::Complete));
    }

    #[test]
    fn setup_requires_the_next_answer_and_retries_unknowns() {
        use SetupAction::{Advance, Complete};
        let buddy = Plist(unsafe { sys::plist_new_dict() });
        let set = |key: &CStr| unsafe {
            sys::plist_dict_set_item(buddy.0, key.as_ptr(), sys::plist_new_bool(1));
        };
        let mut read = SetupRead {
            system: Some(SystemVersion {
                os: "iPadOS".into(),
                version: "26.5".into(),
                build: "test".into(),
            }),
            ..Default::default()
        };
        assert_eq!(read.action(false), None);
        assert!(read.needs_read(true));
        read.observe(None, Some(false), || unreachable!());
        assert_eq!(read.action(true), None);
        read.observe(Some(&buddy), None, || unreachable!());
        assert_eq!(read.action(true), Some(Advance));
        set(LANGUAGE);
        set(LOCALE);
        read.observe(Some(&buddy), Some(false), || unreachable!());
        assert_eq!(read.action(true), Some(Advance));
        read.observe(Some(&buddy), Some(true), || None);
        assert_eq!(read.action(false), Some(Complete));
        assert!(!read.needs_read(false));
        assert_eq!(read.action(true), None);
        assert!(read.needs_read(true));
        read.observe(Some(&buddy), Some(true), || Some(true));
        assert_eq!(read.action(true), Some(Advance));
        read.observe(Some(&buddy), Some(true), || Some(false));
        assert_eq!(read.action(true), Some(Complete));
        assert!(!read.needs_read(true));
        set(c"SetupDone");
        read.observe(Some(&buddy), Some(false), || unreachable!());
        assert_eq!(read.action(true), Some(Complete));
    }
}
