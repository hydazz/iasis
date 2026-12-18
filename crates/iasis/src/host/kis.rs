//! Linux can preserve a USB address and path across a swap. Check the endpoint
//! before acting on the tunnel's DFU identity.

use anyhow::{Context, Result, ensure};
use iasis_protocol::{Port, Status};

use super::{Link, Snapshot, UsbDevice};
use crate::identity::AppleDevice;

impl Link {
    /// The caller holds the port across the decision and any resulting command.
    pub(crate) fn verify_kis(
        &self,
        port: Port,
        generation: u32,
        device: &UsbDevice,
        ecid: u64,
    ) -> Result<()> {
        ensure!(self.shared.work.job_has_device(port), "Debug USB is busy");
        verify(
            port,
            generation,
            device,
            ecid,
            device.info.as_ref().and_then(|info| {
                AppleDevice::from_kis(restorekit::device::from_usb_uncached(info))
            }),
            || {
                let sample = self.observe()?;
                ensure!(
                    self.alive() && sample.0.host.is_some_and(|host| host.id == self.session()),
                    "The hub reconnected"
                );
                Ok(sample)
            },
        )
    }
}

fn verify(
    port: Port,
    generation: u32,
    device: &UsbDevice,
    ecid: u64,
    fresh: Option<AppleDevice>,
    observe: impl FnOnce() -> Result<(Status, Snapshot)>,
) -> Result<()> {
    let number = port.number();
    let fresh = fresh.with_context(|| format!("Couldn't verify the Mac on port {number}."))?;
    ensure!(
        fresh.ecid() == Some(ecid),
        "The Mac on port {number} changed."
    );
    let (status, snapshot) = observe()?;
    ensure!(
        status.ports[port.index()].generation == generation
            && status.ports[port.index()].ecid.is_none_or(|id| id == ecid)
            && snapshot.target(port).is_some_and(|now| {
                now.is_debug_usb()
                    && now.attachment == device.attachment
                    && now
                        .apple
                        .as_ref()
                        .and_then(AppleDevice::ecid)
                        .is_none_or(|id| id == ecid)
            })
            && !snapshot.ecid_elsewhere(port, ecid),
        "The connection on port {number} changed."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dfu::tests::{apple, snapshot, status};
    use crate::topology::Attachment;
    use iasis_protocol::AppleMode;

    #[test]
    fn a_reused_address_requires_a_matching_reply_and_a_stable_route() {
        let port = Port::ALL[0];
        let mut usb = snapshot();
        let mut mac = apple(AppleMode::KisDfu, 0x1881, Some(42));
        mac.attachment = Attachment::presented(&mac.topology, 45);
        usb.ports[0].devices.push(mac.clone());
        let check = |fresh, status, after| verify(port, 2, &mac, 42, fresh, || Ok((status, after)));
        // Neither a missed removal nor a retained tunnel changes this snapshot.
        let replacement = apple(AppleMode::KisDfu, 0x1881, Some(43));
        assert!(check(replacement.apple, status(), usb.clone()).is_err());
        assert!(check(None, status(), usb.clone()).is_err());
        assert!(check(mac.apple.clone(), status(), usb.clone()).is_ok());

        let mut changed = status();
        changed.ports[0].generation += 1;
        assert!(check(mac.apple.clone(), changed, usb.clone()).is_err());
        assert!(check(mac.apple.clone(), status(), snapshot()).is_err());
        usb.ports[0].devices[0].attachment = Attachment::presented(&mac.topology, 46);
        assert!(check(mac.apple.clone(), status(), usb).is_err());
    }
}
