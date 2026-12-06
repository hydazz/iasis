//! Prevent host idle sleep while an operation is in progress. The display may still sleep.

use std::marker::PhantomData;

/// Release on drop. Windows sleep requests belong to the thread that acquired them.
#[must_use]
pub struct Awake {
    _held: Option<keepawake::KeepAwake>,
    _thread: PhantomData<*const ()>,
}

/// A refused power assertion leaves the operation running.
pub fn hold(reason: &str) -> Awake {
    let held = keepawake::Builder::default()
        .idle(true)
        // Desktop suspend requests reach logind as user requests and require a blocking sleep
        // inhibitor.
        .sleep(cfg!(target_os = "linux"))
        .reason(reason)
        .app_name("Iasis")
        .app_reverse_domain("tools.iasis.daemon")
        .create()
        .inspect_err(|error| log::warn!("Cannot keep the host awake ({reason}): {error}"))
        .ok();
    Awake {
        _held: held,
        _thread: PhantomData,
    }
}
