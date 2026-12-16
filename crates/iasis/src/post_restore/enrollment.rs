//! Request the device's assigned enrollment configuration through MCInstall.

use anyhow::{Context, Result, bail, ensure};
use plist::{Dictionary, Value};

use super::{CStr, Handle, OnDevice, Plist, Session, Unconfirmed, c_int, ptr, sys};

const APPLY: &str = "DownloadAndApplyCloudConfiguration";
// MCInstall accepts connections during first boot, before it can answer even a state query.
const MANAGEMENT_TIMEOUT_MS: u32 = 300_000;
/// An idle device answers in about 25 ms.
const STATE_TIMEOUT_MS: u32 = 2_000;
const RECEIVE_TIMEOUT: c_int = -5; // PROPERTY_LIST_SERVICE_E_RECEIVE_TIMEOUT
const MCINSTALL: &CStr = c"com.apple.mobile.MCInstall";

unsafe extern "C" {
    fn property_list_service_client_new(
        device: sys::idevice_t,
        service: Handle,
        client: *mut Handle,
    ) -> c_int;
    fn property_list_service_client_free(client: Handle) -> c_int;
    fn property_list_service_send_xml_plist(client: Handle, request: sys::plist_t) -> c_int;
    fn property_list_service_receive_plist_with_timeout(
        client: Handle,
        response: *mut sys::plist_t,
        timeout_ms: u32,
    ) -> c_int;
}

struct MobileConfig(Handle);

impl Drop for MobileConfig {
    fn drop(&mut self) {
        unsafe { property_list_service_client_free(self.0) };
    }
}

impl MobileConfig {
    fn open(session: &Session) -> Result<Self> {
        session
            .service(MCINSTALL, property_list_service_client_new)
            .map(Self)
    }

    fn request(&self, kind: &str, timeout_ms: u32) -> Result<Dictionary> {
        let request = Plist::strings([("RequestType", kind)])?;
        let code = unsafe { property_list_service_send_xml_plist(self.0, request.0) };
        ensure!(code == 0, "could not send {kind} to the device ({code})");
        let mut reply = Plist(ptr::null_mut());
        let code = unsafe {
            property_list_service_receive_plist_with_timeout(self.0, &mut reply.0, timeout_ms)
        };
        if code != 0 && (kind == APPLY || code == RECEIVE_TIMEOUT) {
            let summary = if kind == APPLY {
                "The device didn't confirm the enrollment request."
            } else {
                "The device did not respond to the management check."
            };
            return Err(
                anyhow::anyhow!("{kind} (property list service error {code})")
                    .context(Unconfirmed(summary)),
            );
        }
        ensure!(
            code == 0,
            "no readable reply to {kind} (property list service error {code})"
        );
        let response: Dictionary = reply
            .xml()
            .and_then(|xml| Ok(plist::from_bytes(&xml)?))
            .context(Unconfirmed(
                "The device returned an unreadable management response.",
            ))?;
        check_response(&response)?;
        Ok(response)
    }
}

fn check_response(response: &Dictionary) -> Result<()> {
    let status = response.get("Status").and_then(Value::as_string);
    if status == Some("Acknowledged") {
        return Ok(());
    }
    let mut reasons = Vec::new();
    let mut sign_in = false;
    for error in response
        .get("ErrorChain")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_dictionary)
    {
        let domain = error.get("ErrorDomain").and_then(Value::as_string);
        let code = error.get("ErrorCode").and_then(Value::as_signed_integer);
        let message = error
            .get("LocalizedDescription")
            .or_else(|| error.get("USEnglishDescription"))
            .and_then(Value::as_string)
            .unwrap_or("Request declined");
        if (domain, code) == (Some("MCCloudConfigErrorDomain"), Some(33000)) {
            sign_in = true;
        }
        reasons.push(match (domain, code) {
            (Some(domain), Some(code)) => format!("{message} ({domain} {code})"),
            (Some(domain), None) => format!("{message} ({domain})"),
            (None, Some(code)) => format!("{message} ({code})"),
            (None, None) => message.to_owned(),
        });
    }
    if sign_in && reasons.len() == 1 {
        return Err(
            anyhow::Error::msg(reasons.remove(0)).context(OnDevice("Sign in on the device."))
        );
    }
    if !reasons.is_empty() {
        bail!("{}", reasons.join(". "));
    }
    ensure!(
        status == Some("Error"),
        Unconfirmed("The device did not confirm the management request.")
    );
    bail!("the device did not accept the management request")
}

fn enrollment_requested(response: &Dictionary, setup_finished: bool) -> Result<bool> {
    let config = response
        .get("CloudConfiguration")
        .and_then(Value::as_dictionary);
    let flag = |key: &str| {
        config
            .and_then(|config| config.get(key))
            .and_then(Value::as_boolean)
    };
    let applied = flag("ConfigurationWasApplied") == Some(true);
    // Waiting on the management server doesn't require another request.
    if !setup_finished && flag("AwaitingConfiguration") == Some(true) {
        return Ok(true);
    }
    ensure!(applied || !setup_finished, FINISHED);
    ensure!(
        applied || flag("CloudConfigurationUIComplete") != Some(true),
        FINISHED
    );
    Ok(applied)
}

const FINISHED: OnDevice = OnDevice("Check the management profile on the device.");

/// Whether enrollment can still be requested, or `None` if the device doesn't answer. The device
/// doesn't store whether a configuration is assigned. Only a request asks Apple.
pub(super) fn left(session: &Session) -> Option<bool> {
    let state = MobileConfig::open(session)
        .and_then(|config| config.request("GetCloudConfiguration", STATE_TIMEOUT_MS))
        .ok()?;
    Some(matches!(enrollment_requested(&state, false), Ok(false)))
}

pub(super) fn enroll(session: &Session) -> Result<bool> {
    let config = MobileConfig::open(session)?;
    let state = config.request("GetCloudConfiguration", MANAGEMENT_TIMEOUT_MS)?;
    if enrollment_requested(&state, session.buddy()?.setup_finished())? {
        return Ok(false);
    }
    let acknowledged = config.request(APPLY, MANAGEMENT_TIMEOUT_MS)?;
    enrollment_requested(&acknowledged, false)?;
    // An applied profile may immediately revoke USB pairing. The acknowledgement still stands.
    if let Ok(state) = config.request("GetCloudConfiguration", 5000) {
        enrollment_requested(&state, false)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::post_restore::error_state;
    use iasis_api::StepState;

    #[test]
    fn enrollment_respects_applied_configuration_and_setup_boundaries() {
        let state = |fields: &[(&str, bool)], finished| {
            let mut configuration = Dictionary::new();
            for &(key, value) in fields {
                configuration.insert(key.into(), value.into());
            }
            let mut response = Dictionary::new();
            response.insert("CloudConfiguration".into(), configuration.into());
            enrollment_requested(&response, finished).map_err(|e| error_state(&e))
        };
        assert_eq!(state(&[], false), Ok(false));
        assert_eq!(state(&[], true), Err(StepState::OnDevice));
        assert_eq!(state(&[("ConfigurationWasApplied", true)], true), Ok(true));
        assert_eq!(state(&[("ConfigurationWasApplied", true)], false), Ok(true));
        assert_eq!(
            state(&[("CloudConfigurationUIComplete", true)], false),
            Err(StepState::OnDevice)
        );
        assert_eq!(state(&[("AwaitingConfiguration", true)], false), Ok(true));
        let mut hold = vec![("AwaitDeviceConfigured", true)];
        assert_eq!(state(&hold, false), Ok(false));
        hold.push(("ConfigurationWasApplied", true));
        assert_eq!(state(&hold, false), Ok(true));
        hold.push(("DeviceConfigured", false));
        assert_eq!(state(&hold, false), Ok(true));
        hold.pop();
        hold.push(("DeviceConfigured", true));
        assert_eq!(state(&hold, false), Ok(true));
    }

    fn refusal(domain: &str, code: i64, description: &str) -> Dictionary {
        let mut error = Dictionary::new();
        error.insert("ErrorDomain".into(), domain.into());
        error.insert("ErrorCode".into(), code.into());
        error.insert("LocalizedDescription".into(), description.into());
        let mut response = Dictionary::new();
        response.insert("Status".into(), "Error".into());
        response.insert(
            "ErrorChain".into(),
            Value::Array(vec![Value::Dictionary(error)]),
        );
        response
    }

    #[test]
    fn only_a_credentials_error_directs_the_user_to_sign_in() {
        let invalid =
            check_response(&refusal("MCProfileErrorDomain", 1000, "Invalid Profile")).unwrap_err();
        assert_eq!(error_state(&invalid), StepState::Failed);
        let credentials = check_response(&refusal(
            "MCCloudConfigErrorDomain",
            33000,
            "The username or password was incorrect",
        ))
        .unwrap_err();
        assert_eq!(error_state(&credentials), StepState::OnDevice);
    }

    #[test]
    fn an_unsupported_url_fails_enrollment_rather_than_waiting_on_the_device() {
        // The reply of an unassigned iPad on iPadOS 27.2.1.
        let unassigned =
            check_response(&refusal("NSURLErrorDomain", -1002, "unsupported URL")).unwrap_err();
        assert_eq!(error_state(&unassigned), StepState::Failed);
    }

    #[test]
    fn an_enrollment_request_needs_an_acknowledgement() {
        let error = check_response(&Dictionary::new()).unwrap_err();
        assert_eq!(error_state(&error), StepState::Unconfirmed);
        let mut accepted = Dictionary::new();
        accepted.insert("Status".into(), "Acknowledged".into());
        assert!(check_response(&accepted).is_ok());
    }
}
