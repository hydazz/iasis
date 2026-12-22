//! Activate a device through mobileactivationd and Apple's activation service.

use std::{
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use reqwest::blocking::Client;

use super::{
    Handle, OnDevice, Plist, Session, Unconfirmed, c_int, check, lockdownd_set_value,
    matches_string, ptr, sys,
};

const ACTIVATION: &str = "https://albert.apple.com/deviceservices/deviceActivation";
const HANDSHAKE: &str = "https://albert.apple.com/deviceservices/drmHandshake";
/// MOBILEACTIVATION_E_PLIST_ERROR, returned when mobileactivationd sends no reply.
const NO_REPLY: c_int = -2;
// A freshly booted phone can answer lockdown before it can produce activation info.
const DEADLINE: Duration = Duration::from_secs(120);
// mobileactivationd has gone silent for a whole 120-second session after an erase,
// then answered a new session's first request.
const REOPEN_AFTER: Duration = Duration::from_secs(30);

/// Activation across the sessions of one job, which share its deadline.
#[derive(Default)]
pub(super) struct Activation {
    deadline: Option<Instant>,
    reopened: bool,
}

impl Activation {
    fn deadline(&mut self) -> Instant {
        *self
            .deadline
            .get_or_insert_with(|| Instant::now() + DEADLINE)
    }

    fn reopen(&mut self) -> bool {
        !std::mem::replace(&mut self.reopened, true)
    }
}

/// Request another paired session to start the activation handshake.
#[derive(Debug, thiserror::Error)]
#[error("mobileactivationd stopped answering")]
pub(super) struct Reopen;

#[derive(Debug, thiserror::Error)]
#[error("starting an activation session failed (mobileactivation error -2)")]
struct NoReply;

/// Since when every handshake request has gone without a reply.
#[derive(Default)]
struct Silence(Option<Instant>);

impl Silence {
    fn reopen(&mut self, error: &anyhow::Error, now: Instant) -> bool {
        if !error.is::<NoReply>() {
            self.0 = None;
            return false;
        }
        now - *self.0.get_or_insert(now) >= REOPEN_AFTER
    }
}

unsafe extern "C" {
    fn mobileactivation_client_new(
        device: sys::idevice_t,
        service: Handle,
        client: *mut Handle,
    ) -> c_int;
    fn mobileactivation_client_free(client: Handle) -> c_int;
    fn mobileactivation_create_activation_session_info(
        client: Handle,
        info: *mut sys::plist_t,
    ) -> c_int;
    fn mobileactivation_create_activation_info_with_session(
        client: Handle,
        handshake: sys::plist_t,
        info: *mut sys::plist_t,
    ) -> c_int;
    fn mobileactivation_activate_with_session(
        client: Handle,
        record: sys::plist_t,
        headers: sys::plist_t,
    ) -> c_int;
}

struct ActivationClient(Handle);

impl Drop for ActivationClient {
    fn drop(&mut self) {
        unsafe { mobileactivation_client_free(self.0) };
    }
}

impl Session<'_> {
    pub(super) fn activation_state(&self) -> Result<bool> {
        let state = self.get(None, Some(c"ActivationState"))?;
        if matches_string(state.0, c"Unactivated") {
            return Ok(false);
        }
        ensure!(
            matches_string(state.0, c"Activated") || matches_string(state.0, c"FactoryActivated"),
            Unconfirmed("The device hasn't confirmed whether it's activated.")
        );
        Ok(true)
    }

    // mobileactivationd closes its service connection after each command.
    fn activation_client(&self) -> Result<ActivationClient> {
        self.service(c"com.apple.mobileactivationd", mobileactivation_client_new)
            .map(ActivationClient)
    }

    fn start_handshake(&self) -> Result<Plist> {
        let mut handshake = Plist(ptr::null_mut());
        let code = unsafe {
            mobileactivation_create_activation_session_info(
                self.activation_client()?.0,
                &mut handshake.0,
            )
        };
        ensure!(code != NO_REPLY, NoReply);
        ensure!(
            code == 0,
            "starting an activation session failed (mobileactivation error {code})"
        );
        Ok(handshake)
    }

    fn activation_info(&self, reply: &[u8]) -> Result<Plist> {
        let challenge = Plist::data(reply);
        let mut info = Plist(ptr::null_mut());
        let code = unsafe {
            mobileactivation_create_activation_info_with_session(
                self.activation_client()?.0,
                challenge.0,
                &mut info.0,
            )
        };
        ensure!(
            code == 0,
            "creating the activation request failed (mobileactivation error {code})"
        );
        Ok(info)
    }

    pub(super) fn activate(&self, ecid: u64, activation: &mut Activation) -> Result<()> {
        let reopened = activation.reopened;
        let result = self.activate_once(activation);
        if reopened {
            match &result {
                Ok(()) => log::info!("{ecid:#X}: the new session recovered activation"),
                Err(error) => {
                    log::warn!("{ecid:#X}: the new session didn't recover activation: {error:#}")
                }
            }
        }
        result
    }

    fn activate_once(&self, activation: &mut Activation) -> Result<()> {
        let http = Client::builder()
            .timeout(Duration::from_secs(45))
            .user_agent("iOS Device Activator (MobileActivation-20)")
            .build()?;
        let deadline = activation.deadline();
        let mut silence = Silence::default();
        let info = loop {
            ensure!(
                Instant::now() < deadline,
                "Timed out waiting for activation information."
            );
            let result = match self.start_handshake() {
                Ok(handshake) => {
                    let reply = http
                        .post(HANDSHAKE)
                        .header("Accept", "application/xml")
                        .header("Content-Type", "application/x-apple-plist")
                        .body(handshake.xml()?)
                        .send()?
                        .error_for_status()?
                        .bytes()?;
                    self.activation_info(&reply)
                }
                Err(error) => Err(error),
            };
            match result {
                Ok(info) => break info,
                Err(error) if Instant::now() >= deadline => return Err(error),
                Err(error) if silence.reopen(&error, Instant::now()) && activation.reopen() => {
                    return Err(error.context(Reopen));
                }
                Err(error) => log::debug!("Waiting for device activation info: {error:#}"),
            }
            thread::sleep(Duration::from_secs(5));
            if self.activation_state()? {
                return Ok(());
            }
        };
        let info = String::from_utf8(info.xml()?)?;
        let response = http
            .post(ACTIVATION)
            .header("Accept", "application/xml")
            .form(&[("activation-info", info)])
            .send()?
            .error_for_status()?;
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        ensure!(
            content_type != "application/x-buddyml",
            OnDevice("Check activation on the device.")
        );
        ensure!(
            matches!(
                content_type,
                "text/xml" | "application/xml" | "application/x-apple-plist"
            ),
            "the activation service did not return an activation record"
        );
        let headers = Plist::strings(
            response
                .headers()
                .iter()
                .filter_map(|(k, v)| Some((k.as_str(), v.to_str().ok()?))),
        )?;
        let record = Plist::data(&response.bytes()?);
        let code = unsafe {
            mobileactivation_activate_with_session(self.activation_client()?.0, record.0, headers.0)
        };
        ensure!(
            code == 0,
            "applying the activation record failed (mobileactivation error {code})"
        );
        ensure!(
            self.activation_state()
                .context(Unconfirmed("The device has not confirmed activation."))?,
            Unconfirmed("The device has not confirmed activation.")
        );
        check(unsafe {
            lockdownd_set_value(
                self.0.lockdown_ptr().cast(),
                ptr::null(),
                c"ActivationStateAcknowledged".as_ptr(),
                sys::plist_new_bool(1),
            )
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_silent_handshake_for_30_seconds_asks_for_one_new_session() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let silent = || anyhow::Error::from(NoReply);
        let mut silence = Silence::default();
        for seconds in [0, 5, 25] {
            assert!(!silence.reopen(&silent(), at(seconds)));
        }
        assert!(!silence.reopen(&anyhow::anyhow!("other"), at(30)));
        for seconds in [35, 60] {
            assert!(!silence.reopen(&silent(), at(seconds)));
        }
        assert!(silence.reopen(&silent(), at(65)));
        assert!(silence.reopen(&silent().context("wrapped"), at(70)));

        let mut activation = Activation::default();
        let deadline = activation.deadline();
        assert!(activation.reopen());
        assert!(!activation.reopen());
        assert_eq!(activation.deadline(), deadline);
        assert!(silent().context(Reopen).is::<Reopen>());
    }
}
