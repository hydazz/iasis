//! Windows USB inventory and physical port discovery.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};

use iasis_protocol::{PORT_COUNT, Port};
use nusb::DeviceInfo;
use windows_sys::Win32::Devices::{
    DeviceAndDriverInstallation::{
        CM_Get_Child, CM_Get_DevNode_PropertyW, CM_Get_Device_IDW, CM_Get_Parent, CM_Get_Sibling,
        CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CR_SUCCESS, MAX_DEVICE_ID_LEN,
    },
    Properties::{
        DEVPKEY_Device_Address, DEVPKEY_Device_ContainerId, DEVPROP_TYPE_GUID, DEVPROP_TYPE_UINT32,
    },
};

use super::{Attachment, UsbDevice};
use crate::Topology;

const DEPTH: usize = 8;

pub(super) fn devices(devices: Vec<DeviceInfo>) -> Vec<UsbDevice> {
    let located: HashMap<String, Topology> = devices
        .iter()
        .filter(|device| !device.port_chain().is_empty())
        .map(|device| {
            (
                key(device.instance_id()),
                Topology {
                    bus: device.bus_id().to_owned(),
                    port_chain: device.port_chain().to_vec(),
                },
            )
        })
        .collect();
    devices
        .into_iter()
        .filter(has_interface)
        .map(|info| {
            let presented = below_ancestor(
                info.parent_instance_id(),
                info.port_number(),
                info.port_chain(),
                &located,
                ancestors,
            );
            let mut device = UsbDevice::from(info);
            if let Some(topology) = presented {
                device.attachment = Attachment::presented(&topology, device.attachment.address());
                device.topology = topology;
            }
            device
        })
        .collect()
}

pub(crate) type PnpPorts = HashMap<Topology, [Option<u16>; PORT_COUNT]>;

/// A child without a driver can exist before Windows publishes its USB device interface.
pub(crate) fn pnp_ports<'a>(listed: impl Iterator<Item = &'a DeviceInfo>) -> PnpPorts {
    let mut result = HashMap::new();
    for management in crate::hubs(listed.cloned(), None) {
        let path = Topology {
            bus: management.bus_id().to_owned(),
            port_chain: management.port_chain().to_vec(),
        };
        let hub_id = management.parent_instance_id();
        if super::hub_path(&path).is_err() || usb_ids(hub_id) != Some(super::USB2_HUB) {
            continue;
        }
        let Some(hub) = locate(hub_id) else {
            continue;
        };
        let mut child = 0;
        // SAFETY: Configuration Manager writes a local devnode handle to child on success.
        let mut found = unsafe { CM_Get_Child(&mut child, hub, 0) };
        let mut ports = [None; PORT_COUNT];
        while found == CR_SUCCESS {
            if let Some((port, pid)) =
                device_id(child).and_then(|id| apple_port(&id, || child_address(child)))
            {
                ports[port.index()] = Some(pid);
            }
            // SAFETY: child is a devnode returned by the preceding successful call.
            found = unsafe { CM_Get_Sibling(&mut child, child, 0) };
        }
        if ports.iter().any(Option::is_some) {
            result.insert(path, ports);
        }
    }
    result
}

pub(crate) fn has_interface(info: &DeviceInfo) -> bool {
    info.driver().is_some() || !apple_transport(info.vendor_id(), info.product_id())
}

fn apple_transport(vid: u16, pid: u16) -> bool {
    vid == restorekit::device::APPLE_VID
        && matches!(
            pid,
            restorekit::device::KIS_PID | restorekit::device::DFU_PID
        )
}

fn apple_port(id: &OsStr, address: impl FnOnce() -> Option<u32>) -> Option<(Port, u16)> {
    let (vid, pid) = usb_ids(id)?;
    if !apple_transport(vid, pid) {
        return None;
    }
    Some((Port::try_from(u8::try_from(address()?).ok()?).ok()?, pid))
}

fn child_address(node: u32) -> Option<u32> {
    // For a direct USB child, Address is its port on the parent hub.
    let (mut kind, mut address) = (0, 0u32);
    let mut size = size_of_val(&address) as u32;
    // SAFETY: address has the four bytes specified by size.
    let cr = unsafe {
        CM_Get_DevNode_PropertyW(
            node,
            &DEVPKEY_Device_Address,
            &mut kind,
            (&raw mut address).cast(),
            &mut size,
            0,
        )
    };
    (cr == CR_SUCCESS && kind == DEVPROP_TYPE_UINT32 && size == 4).then_some(address)
}

/// The instance suffix can be a system-generated location or an Apple serial string.
fn usb_ids(id: &OsStr) -> Option<(u16, u16)> {
    let id = key(id);
    let (hardware, _) = id.strip_prefix(r"USB\VID_")?.split_once('\\')?;
    let (vid, pid) = hardware.split_once("&PID_")?;
    Some((
        u16::from_str_radix(vid, 16).ok()?,
        u16::from_str_radix(pid, 16).ok()?,
    ))
}

/// Both functions of a USB 3 hub share a BOS Container ID. Windows can also assign or inherit
/// one when the descriptor is absent.
pub(super) fn containers(devices: &[DeviceInfo]) -> Vec<(Topology, [u8; 16])> {
    devices
        .iter()
        .filter(|device| device.class() == 0x09 && !device.port_chain().is_empty())
        .filter_map(|device| {
            let id = container_id(locate(device.instance_id())?)?;
            let location = Topology {
                bus: device.bus_id().to_owned(),
                port_chain: device.port_chain().to_vec(),
            };
            Some((location, id))
        })
        .collect()
}

/// Exclude the Windows sentinel for devices with no container.
fn container_id(node: u32) -> Option<[u8; 16]> {
    const NONE: [u8; 16] = [
        0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    ];
    let mut kind = 0;
    let mut id = [0u8; 16];
    let mut size = id.len() as u32;
    // SAFETY: the buffer's length is passed with it.
    let result = unsafe {
        CM_Get_DevNode_PropertyW(
            node,
            &DEVPKEY_Device_ContainerId,
            &mut kind,
            id.as_mut_ptr(),
            &mut size,
            0,
        )
    };
    (result == CR_SUCCESS && kind == DEVPROP_TYPE_GUID && size == 16 && id != NONE).then_some(id)
}

fn ancestors(id: &OsStr) -> impl Iterator<Item = OsString> + use<> {
    std::iter::successors(locate(id), |&node| parent(node))
        .take(DEPTH)
        .map_while(device_id)
}

fn below_ancestor<I: Iterator<Item = OsString>>(
    parent_id: &OsStr,
    port: u32,
    reported: &[u8],
    located: &HashMap<String, Topology>,
    ancestors: impl FnOnce(&OsStr) -> I,
) -> Option<Topology> {
    // A device on the virtual root hub can retain its former physical PCI location.
    if !reported.is_empty() && !key(parent_id).starts_with(r"USB\ROOT_HUB") {
        return None;
    }
    let port = u8::try_from(port).ok().filter(|&port| port != 0)?;
    for id in ancestors(parent_id) {
        if let Some(found) = located.get(&key(&id)) {
            if !reported.is_empty() && usb_ids(&id) != Some(UsbDevice::DEBUG_USB_IDS) {
                return None;
            }
            let mut topology = found.clone();
            topology.port_chain.push(port);
            return Some(topology);
        }
    }
    None
}

/// Instance IDs compare without case; Windows reports them in both.
fn key(id: &OsStr) -> String {
    id.to_string_lossy().to_uppercase()
}

fn locate(id: &OsStr) -> Option<u32> {
    let id: Vec<u16> = id.encode_wide().chain([0]).collect();
    let mut node = 0;
    // SAFETY: `id` is NUL-terminated and outlives the call.
    let result = unsafe { CM_Locate_DevNodeW(&mut node, id.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) };
    (result == CR_SUCCESS).then_some(node)
}

fn parent(node: u32) -> Option<u32> {
    let mut parent = 0;
    // SAFETY: `parent` is a valid out pointer.
    let result = unsafe { CM_Get_Parent(&mut parent, node, 0) };
    (result == CR_SUCCESS).then_some(parent)
}

fn device_id(node: u32) -> Option<OsString> {
    let mut id = [0u16; MAX_DEVICE_ID_LEN as usize + 1];
    // SAFETY: the buffer's length is passed with it.
    let result = unsafe { CM_Get_Device_IDW(node, id.as_mut_ptr(), id.len() as u32, 0) };
    if result != CR_SUCCESS {
        return None;
    }
    let length = id.iter().position(|&c| c == 0).unwrap_or(id.len());
    Some(OsString::from_wide(&id[..length]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restore_device_on_the_kis_root_uses_its_live_ancestry() {
        let root = r"USB\ROOT_HUB30\9&2A1B3C4D&0&0";
        let bridge = r"USB\VID_05AC&PID_1881\6&5E6F7A8B&0&1";
        let hub = r"USB\VID_0424&PID_4206\5&3C4D5E6F&0&3";
        let usb2 = Topology {
            bus: "PCIROOT(0)#PCI(1400)#USBROOT(0)".into(),
            port_chain: vec![3, 1],
        };
        let located = HashMap::from([
            (key(OsStr::new(bridge)), usb2.clone()),
            (
                key(OsStr::new(hub)),
                Topology {
                    port_chain: vec![3],
                    ..usb2.clone()
                },
            ),
        ]);
        let parents = [
            root,
            r"RSM\VID_05AC&PID_3015\8&4B5C6D7&0&03",
            r"KIS\VID_05AC&PID_0001\7&6A7B8C9D&3&01",
            bridge,
        ];
        for reported in [&[2, 1][..], &[]] {
            let path = below_ancestor(OsStr::new(root), 1, reported, &located, |_| {
                parents.into_iter().map(OsString::from)
            });
            assert_eq!(
                path,
                Some(Topology {
                    port_chain: vec![3, 1, 1],
                    ..usb2.clone()
                })
            );
        }
        // A device attached to an ordinary hub keeps its reported location.
        assert_eq!(
            below_ancestor(OsStr::new(hub), 1, &[2, 1], &located, |_| {
                std::iter::once(OsString::from(hub))
            }),
            None
        );
        assert_eq!(
            below_ancestor(OsStr::new(root), 1, &[2, 1], &located, |_| {
                [root, hub].into_iter().map(OsString::from)
            }),
            None
        );
    }

    #[test]
    fn direct_apple_ports_use_the_devnode_address() {
        for number in 1..=3 {
            let id = format!(r"USB\VID_05AC&PID_1881\6&5E6F7A8B&0&{number}");
            assert_eq!(
                apple_port(OsStr::new(&id), || Some(u32::from(number))),
                Some((Port::try_from(number).unwrap(), 0x1881))
            );
        }
        let id = OsStr::new(r"USB\VID_05AC&PID_1881\6&5E6F7A8B&0&1");
        assert_eq!(apple_port(id, || Some(3)), Some((Port::ALL[2], 0x1881)));
        assert_eq!(apple_port(id, || Some(6)), None);
    }

    #[test]
    fn usb_ids_use_the_physical_device_and_discard_the_instance_suffix() {
        for port in 1..=3 {
            let id = format!(r"USB\VID_05AC&PID_1881\6&5E6F7A8B&0&{port}");
            assert_eq!(usb_ids(OsStr::new(&id)), Some((0x05ac, 0x1881)));
        }
        let dfu = r"USB\VID_05AC&PID_1227\SDOM:01_CPID:8103_ECID:000000000000002A";
        assert_eq!(usb_ids(OsStr::new(dfu)), Some((0x05ac, 0x1227)));
        let hub = r"USB\VID_0424&PID_4206\5&3c4d5e6f&0&3";
        assert_eq!(usb_ids(OsStr::new(hub)), Some(super::super::USB2_HUB));
        assert_eq!(
            usb_ids(OsStr::new(r"USB\VID_05AC&PID_12AB&MI_00\7&7C8D9EAF&0&0000")),
            None
        );
    }
}
