//! Apple Internet Sharing eligibility and public USB Ethernet functions.

use iasis_protocol::{AppleMode, Port, Status};

use crate::topology::{PortDevices, Snapshot, UsbDevice};

fn candidate(port: &PortDevices) -> Option<&UsbDevice> {
    let device = port.target()?;
    (device.vendor_id == restorekit::device::APPLE_VID
        && device.apple.as_ref()?.mode == AppleMode::Booted)
        .then_some(device)
}

pub(crate) fn target<'a>(
    status: &Status,
    snapshot: &'a Snapshot,
    port: Port,
) -> Option<&'a UsbDevice> {
    let state = &status.ports[port.index()];
    if !state.occupied() || state.restoring() {
        return None;
    }
    candidate(&snapshot.ports[port.index()])
}

#[cfg(target_os = "macos")]
pub(crate) fn matches_attachment(port: &PortDevices, id: u64) -> bool {
    candidate(port).and_then(|device| device.attachment.id()) == Some(id)
}

/// The privileged broker checks the attachment independently of the agent's request.
#[cfg(target_os = "macos")]
pub fn sharing_interface(id: u64) -> std::io::Result<String> {
    use std::io;
    let interface = super::interfaces()?.remove(&id).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "no public USB Ethernet interface for this attachment",
        )
    })?;
    let port = crate::topology::port_for_attachment(id)?;
    if !port.is_some_and(|port| matches_attachment(&port, id)) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "USB attachment is not an Iasis port target",
        ));
    }
    Ok(interface)
}

#[cfg(target_os = "linux")]
/// Include the active configuration in the preparation key. usbmuxd can switch it
/// without assigning the device a new USB address.
pub(super) fn usb_configurations() -> std::io::Result<std::collections::BTreeMap<u64, u8>> {
    use nusb::MaybeFuture;
    Ok(nusb::list_devices()
        .wait()?
        .filter_map(|device| {
            if device.vendor_id() != restorekit::device::APPLE_VID {
                return None;
            }
            let id = crate::topology::Attachment::of(&device).id()?;
            let value =
                std::fs::read_to_string(device.sysfs_path().join("bConfigurationValue")).ok()?;
            Some((id, value.trim().parse().ok()?))
        })
        .collect())
}

#[cfg(any(target_os = "linux", test))]
pub fn public_ncm_control(
    vendor: u16,
    product: u16,
    config: &nusb::descriptors::ConfigurationDescriptor<'_>,
) -> Option<u8> {
    use nusb::{descriptors::TransferType, transfer::Direction};
    use restorekit::UsbMode;
    let signature = |i: nusb::descriptors::InterfaceDescriptor<'_>| {
        (i.interface_number(), i.class(), i.subclass(), i.protocol())
    };
    if vendor != restorekit::device::APPLE_VID {
        return None;
    }
    let mode = restorekit::device::describe(vendor, product, "").mode;
    if mode == UsbMode::Booted {
        // ncmAuxBringup lists public NCM before Aux. Inspect the whole configuration to
        // distinguish Aux-only mode.
        return config
            .interfaces()
            .map(|i| signature(i.first_alt_setting()))
            .eq([(0, 2, 13, 0), (1, 10, 0, 1), (2, 2, 13, 0), (3, 10, 0, 1)])
            .then_some(0);
    }
    // The booted iPad keeps PTP and usbmux alongside its network functions.
    // RestoreOS also exposes usbmux and NCM, and can present the same product
    // ID, but has no PTP interface.
    if !matches!(mode, UsbMode::Mobile | UsbMode::Restore)
        || !config
            .interfaces()
            .any(|i| matches!(signature(i.first_alt_setting()), (_, 6, 1, 1)))
        || !config
            .interfaces()
            .any(|i| matches!(signature(i.first_alt_setting()), (_, 0xff, 0xfe, 2)))
    {
        return None;
    }
    // Only the public iOS NCM control function has an interrupt IN endpoint.
    let mut candidates = config.interfaces().filter_map(|i| {
        let i = i.first_alt_setting();
        (matches!(signature(i.clone()), (_, 2, 13, 0))
            && i.endpoints().any(|ep| {
                ep.direction() == Direction::In && ep.transfer_type() == TransferType::Interrupt
            }))
        .then_some(i.interface_number())
    });
    let candidate = candidates.next()?;
    candidates.next().is_none().then_some(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ios_network_config(ptp_class: u8, endpoint_attributes: u8) -> Vec<u8> {
        let mut bytes = vec![9, 2, 70, 0, 6, 5, 0, 0x80, 0];
        bytes.extend_from_slice(&[9, 4, 0, 0, 0, ptp_class, 1, 1, 0]);
        bytes.extend_from_slice(&[9, 4, 1, 0, 0, 0xff, 0xfe, 2, 0]); // usbmux
        bytes.extend_from_slice(&[9, 4, 2, 0, 1, 2, 13, 0, 0]); // public control
        bytes.extend_from_slice(&[7, 5, 0x83, endpoint_attributes, 16, 0, 1]);
        bytes.extend_from_slice(&[9, 4, 3, 0, 0, 10, 0, 1, 0]); // public data
        bytes.extend_from_slice(&[9, 4, 4, 0, 0, 2, 13, 0, 0]); // restricted control
        bytes.extend_from_slice(&[9, 4, 5, 0, 0, 10, 0, 1, 0]); // restricted data
        bytes
    }

    #[test]
    fn ios_sharing_requires_the_booted_personality_and_public_ncm_function() {
        let control = |ptp_class, endpoint_attributes| {
            let bytes = ios_network_config(ptp_class, endpoint_attributes);
            public_ncm_control(
                0x05ac,
                0x12ac,
                &nusb::descriptors::ConfigurationDescriptor::new(&bytes).unwrap(),
            )
        };
        assert_eq!(control(6, 3), Some(2));
        assert_eq!(control(0xff, 3), None);
        assert_eq!(control(6, 2), None); // endpoint uses bulk instead of interrupt
    }

    #[test]
    fn only_the_public_apple_ncm_control_interface_owns_a_sharing_link() {
        use crate::topology::linux::{linux_usb_id, ncm_device};
        use std::{fs, os::unix::fs::symlink};
        let root = tempfile::tempdir().unwrap();
        let usb = root.path().join("2-1.3");
        let net = root.path().join("usb0");
        let control = usb.join("2-1.3:5.2");
        fs::create_dir_all(&control).unwrap();
        fs::create_dir(&net).unwrap();
        symlink(&control, net.join("device")).unwrap();
        symlink("/sys/bus/usb/drivers/cdc_ncm", control.join("driver")).unwrap();
        fs::write(usb.join("busnum"), "2\n").unwrap();
        fs::write(usb.join("devpath"), "1.3\n").unwrap();
        fs::write(usb.join("devnum"), "13\n").unwrap();
        fs::write(usb.join("bConfigurationValue"), "5\n").unwrap();
        fs::write(control.join("bInterfaceNumber"), "02\n").unwrap();
        let device: [u8; 18] = [
            18, 1, 0, 2, 0, 0, 0, 64, 0xac, 5, 0xab, 0x12, 0, 1, 0, 0, 0, 1,
        ];
        let mut bytes = device.to_vec();
        bytes.extend_from_slice(&ios_network_config(6, 3));
        fs::write(usb.join("descriptors"), &bytes).unwrap();
        let id = linux_usb_id(2, 13, &[1, 3]).unwrap();
        assert_eq!(ncm_device(&net, public_ncm_control), Some(id));
        fs::write(control.join("bInterfaceNumber"), "04\n").unwrap();
        assert_eq!(ncm_device(&net, public_ncm_control), None);
        fs::write(control.join("bInterfaceNumber"), "02\n").unwrap();
        bytes[8] = 0;
        fs::write(usb.join("descriptors"), bytes).unwrap();
        assert_eq!(ncm_device(&net, |_, _, _| Some(2)), Some(id));
        assert_eq!(ncm_device(&net, public_ncm_control), None);
    }

    #[test]
    fn mac_public_and_auxiliary_interfaces_are_distinct_from_auxiliary_only() {
        use nusb::descriptors::ConfigurationDescriptor;
        let mut bytes = vec![9, 2, 45, 0, 4, 1, 0, 0xc0, 0];
        for (number, class, subclass, protocol) in
            [(0, 2, 13, 0), (1, 10, 0, 1), (2, 2, 13, 0), (3, 10, 0, 1)]
        {
            bytes.extend_from_slice(&[9, 4, number, 0, 0, class, subclass, protocol, 0]);
        }
        let config = ConfigurationDescriptor::new(&bytes).unwrap();
        assert_eq!(public_ncm_control(0x05ac, 0x1905, &config), Some(0));
        bytes[2] = 27;
        bytes[4] = 2;
        let aux_only = ConfigurationDescriptor::new(&bytes).unwrap();
        assert_eq!(public_ncm_control(0x05ac, 0x1905, &aux_only), None);
    }
}
