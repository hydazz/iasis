//! Prepare a running Apple device for Internet Sharing on Linux.

use std::time::Duration;

use anyhow::{Context, Result, ensure};
use iasis::sharing::apple::public_ncm_control;
use nusb::{
    MaybeFuture,
    transfer::{ControlIn, ControlType, Recipient},
};

fn usb_device(target: u64) -> Result<nusb::DeviceInfo> {
    nusb::list_devices()
        .wait()?
        .find(|d| iasis::topology::Attachment::of(d).id() == Some(target))
        .context("USB attachment disappeared")
}

pub(crate) fn prepare_usb(target: u64) -> Result<()> {
    use restorekit::UsbMode;
    let info = usb_device(target)?;
    // A booted iPad's network personality can present the restore OS's ID.
    let mode = restorekit::device::describe(info.vendor_id(), info.product_id(), "").mode;
    if !matches!(mode, UsbMode::Booted | UsbMode::Mobile | UsbMode::Restore) {
        println!("UNSUPPORTED");
        return Ok(());
    }
    let product = info.product_id();
    let device = info
        .open()
        .wait()
        .context("open Apple USB device for network configuration (requires USB device access)")?;
    let desc = device.device_descriptor();
    let current = usb_device(target)?;
    ensure!(
        desc.vendor_id() == info.vendor_id()
            && desc.product_id() == product
            && current.vendor_id() == info.vendor_id()
            && current.product_id() == product,
        "USB attachment changed"
    );
    if iasis::sharing::interfaces()?.contains_key(&target) {
        return Ok(());
    }

    if let Ok(active) = device.active_configuration()
        && let Some(interface) = public_ncm_control(info.vendor_id(), product, &active)
    {
        let value = active.configuration_value();
        println!(
            "BLOCKED USB configuration {value} is active, but Linux has no network interface for USB interface {interface}. Check cdc_ncm support for 05ac:{product:04x}."
        );
        return Ok(());
    }
    for config in device.configurations() {
        if public_ncm_control(info.vendor_id(), product, &config).is_some() {
            // The agent's usbmuxd gives a running iPad its highest configuration with usbmux,
            // which in network mode also carries USB Ethernet.
            if mode != UsbMode::Booted {
                return Ok(());
            }
            let value = config.configuration_value();
            return device
                .set_configuration(value)
                .wait()
                .with_context(|| format!("select USB network configuration {value}"));
        }
    }

    // iOS advertises its public NCM configuration only after entering mode 3.
    let initial_ios = matches!(mode, UsbMode::Mobile | UsbMode::Restore)
        && desc.num_configurations() <= 4
        && device.configurations().any(|config| {
            let has = |signature| {
                config.interfaces().any(|interface| {
                    let i = interface.first_alt_setting();
                    (i.class(), i.subclass(), i.protocol()) == signature
                })
            };
            has((0xff, 0xfe, 2)) && has((6, 1, 1))
        });
    if !initial_ios {
        println!("UNSUPPORTED");
        return Ok(());
    }
    let request = |request, index, length| {
        device
            .control_in(
                ControlIn {
                    control_type: ControlType::Vendor,
                    recipient: Recipient::Device,
                    request,
                    value: 0,
                    index,
                    length,
                },
                Duration::from_secs(1),
            )
            .wait()
    };
    let mode = request(0x45, 0, 4).context("read Apple USB mode")?;
    ensure!(
        mode.as_slice() == [3, 3, 3, 0],
        "device is not in its initial USB mode"
    );
    let accepted = request(0x52, 3, 1).context("request Apple USB networking mode")?;
    ensure!(
        accepted.as_slice() == [0],
        "device declined USB networking mode"
    );
    Ok(())
}
