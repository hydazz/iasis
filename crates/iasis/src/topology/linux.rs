use std::{fs, io, path::Path};

use super::HostPort;
use crate::Topology;

#[cfg(target_os = "linux")]
pub(super) fn host(management: &Topology, devices: &[nusb::DeviceInfo]) -> io::Result<super::Host> {
    let device = devices
        .iter()
        .find(|device| {
            device.bus_id() == management.bus && device.port_chain() == management.port_chain
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Iasis management device disappeared",
            )
        })?;
    let hub = device
        .sysfs_path()
        .parent()
        .ok_or_else(|| io::Error::other("management device has no parent hub"))?;
    // Linux 6.4 and later expose the BOS read at enumeration.
    let containers = devices
        .iter()
        .filter(|device| device.class() == 0x09)
        .filter_map(|device| {
            let bos = fs::read(device.sysfs_path().join("bos_descriptors")).ok()?;
            let location = Topology {
                bus: device.bus_id().to_owned(),
                port_chain: device.port_chain().to_vec(),
            };
            Some((location, container_id(&bos)?))
        })
        .collect();
    Ok(super::Host {
        ports: upstream_ports(hub)?,
        containers,
    })
}

/// The Container ID in a BOS descriptor set (USB 3.2 §9.6.2.3).
fn container_id(bos: &[u8]) -> Option<[u8; 16]> {
    let [5, 0x0f, low, high, ..] = *bos else {
        return None;
    };
    let mut capabilities = bos.get(5..usize::from(u16::from_le_bytes([low, high])))?;
    while let [length, 0x10, kind, ..] = *capabilities {
        let (capability, rest) = capabilities.split_at_checked(usize::from(length).max(3))?;
        if kind == 0x04 {
            let id: [u8; 16] = capability.get(4..)?.try_into().ok()?;
            return (id != [0; 16]).then_some(id);
        }
        capabilities = rest;
    }
    None
}

fn upstream_ports(hub: &Path) -> io::Result<Vec<HostPort>> {
    let port = match fs::canonicalize(hub.join("port")) {
        Ok(path) => read_port(&path)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut ports = Vec::new();
    if let Some(peer) = &port.peer {
        ports.push(read_port(Path::new(peer))?);
    }
    ports.push(port);
    Ok(ports)
}

fn read_port(path: &Path) -> io::Result<HostPort> {
    let topology = path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(parse_port_name)
        .ok_or_else(|| io::Error::other("invalid sysfs USB port name"))?;
    let peer = match fs::canonicalize(path.join("peer")) {
        Ok(path) => Some(path.to_string_lossy().into_owned()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    Ok(HostPort {
        path: fs::canonicalize(path)?.to_string_lossy().into_owned(),
        topology,
        peer,
    })
}

// Linux sysfs names root hub ports usbN-portN and downstream ports N-P[.P...]-portN.
fn parse_port_name(name: &str) -> Option<Topology> {
    let (hub, port) = name.rsplit_once("-port")?;
    let port: u8 = port.parse().ok().filter(|port| *port != 0)?;
    let (bus, mut port_chain) = if let Some(bus) = hub.strip_prefix("usb") {
        (bus, Vec::new())
    } else {
        let (bus, path) = hub.split_once('-')?;
        let chain: Option<Vec<u8>> = path
            .split('.')
            .map(|part| part.parse().ok().filter(|port| *port != 0))
            .collect();
        (bus, chain?)
    };
    let bus = bus.parse::<u8>().ok().filter(|bus| *bus != 0)?;
    port_chain.push(port);
    Some(Topology {
        // nusb uses the three-digit bus ID found under /dev/bus/usb.
        bus: format!("{bus:03}"),
        port_chain,
    })
}

/// A Linux USB address is reused. Bind it to the connector path in this
/// enumeration, including every hub between the target and its root bus.
pub fn linux_usb_id(bus: u8, address: u8, ports: &[u8]) -> Option<u64> {
    // USB permits six non-root tiers. Zero terminates the path.
    if bus == 0 || address == 0 || ports.is_empty() || ports.len() > 6 || ports.contains(&0) {
        return None;
    }
    let mut bytes = [0; 8];
    bytes[0] = bus;
    bytes[1] = address;
    bytes[2..2 + ports.len()].copy_from_slice(ports);
    Some(u64::from_be_bytes(bytes))
}

/// Whether an Iasis hub function is among the device's ancestors, as the udev rule that grants
/// the agent its devices checks.
#[cfg(target_os = "linux")]
pub fn behind_hub(device: &nusb::DeviceInfo) -> bool {
    let id = |dir: &Path, name| {
        u16::from_str_radix(fs::read_to_string(dir.join(name)).ok()?.trim(), 16).ok()
    };
    let Ok(path) = fs::canonicalize(device.sysfs_path()) else {
        return false;
    };
    path.ancestors()
        .skip(1)
        .map_while(|dir| Some((id(dir, "idVendor")?, id(dir, "idProduct")?)))
        .any(|hub| hub == super::USB2_HUB || hub == super::SUPERSPEED_HUB)
}

type NcmControl = fn(u16, u16, &nusb::descriptors::ConfigurationDescriptor<'_>) -> Option<u8>;

#[cfg(target_os = "linux")]
pub(crate) fn ncm_interfaces(
    select: NcmControl,
) -> io::Result<std::collections::BTreeMap<u64, String>> {
    use std::collections::BTreeMap;
    let mut interfaces = BTreeMap::new();
    let mut ambiguous = Vec::new();
    for entry in fs::read_dir("/sys/class/net")? {
        let entry = entry?;
        let Some(key) = ncm_device(&entry.path(), select) else {
            continue;
        };
        if interfaces
            .insert(key, entry.file_name().to_string_lossy().into_owned())
            .is_some()
        {
            ambiguous.push(key);
        }
    }
    for key in ambiguous {
        interfaces.remove(&key);
    }
    Ok(interfaces)
}

pub(crate) fn ncm_device(net: &Path, select: NcmControl) -> Option<u64> {
    use nusb::descriptors::{ConfigurationDescriptor, DeviceDescriptor};
    let control = fs::canonicalize(net.join("device")).ok()?;
    if fs::read_link(control.join("driver")).ok()?.file_name()? != "cdc_ncm" {
        return None;
    }
    let usb = control.parent()?;
    let attr = |node: &Path, name: &str| fs::read_to_string(node.join(name)).ok();
    let number = u8::from_str_radix(attr(&control, "bInterfaceNumber")?.trim(), 16).ok()?;
    let active: u8 = attr(usb, "bConfigurationValue")?.trim().parse().ok()?;
    let bytes = fs::read(usb.join("descriptors")).ok()?;
    let device = DeviceDescriptor::new(&bytes)?;
    let mut configs = bytes.get(usize::from(bytes[0])..)?;
    loop {
        let config = ConfigurationDescriptor::new(configs)?;
        if config.configuration_value() == active {
            if select(device.vendor_id(), device.product_id(), &config) != Some(number) {
                return None;
            }
            let path = attr(usb, "devpath")?;
            let ports: Vec<u8> = path
                .trim()
                .split('.')
                .map(str::parse)
                .collect::<Result<_, _>>()
                .ok()?;
            return linux_usb_id(
                attr(usb, "busnum")?.trim().parse().ok()?,
                attr(usb, "devnum")?.trim().parse().ok()?,
                &ports,
            );
        }
        configs = &configs[config.as_bytes().len()..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn reads_the_container_id_both_usb7206_functions_report() {
        // Captured from two hubs on one Linux host: USB 2 function, then
        // SuperSpeed function, of each.
        let ids = [
            "050f2a00030710021ea200000a1003000e00010ae70014100400000000000000002e280f16030a000602",
            "050f4900050710021ea200000a1003000e00010ae7001c100a00230000000011000030000500b000050031400a00b1400a0014100400000000000000002e280f16030a00060203100b",
            "050f2a00030710021ea200000a1003000e00010ae70014100400000000000000002e280f16030a000502",
            "050f4900050710021ea200000a1003000e00010ae7001c100a00230000000011000030000500b000050031400a00b1400a0014100400000000000000002e280f16030a00050203100b",
        ]
        .map(|bos| container_id(&hex(bos)).unwrap());
        assert_eq!(ids[0], ids[1]);
        assert_eq!(ids[2], ids[3]);
        assert_ne!(ids[0], ids[2]);
        // The USB2 Controller Hub function reports no Container ID.
        assert_eq!(container_id(&hex("050f0c00010710021ea20000")), None);
        assert_eq!(container_id(&hex("050f0c00010010021ea20000")), None);
    }

    #[test]
    fn linux_attachment_requires_both_the_enumeration_and_port_path() {
        let id = linux_usb_id(2, 13, &[1, 3]).unwrap();
        assert_ne!(linux_usb_id(2, 13, &[1, 4]), Some(id));
        assert_ne!(linux_usb_id(2, 14, &[1, 3]), Some(id));
    }

    #[test]
    fn parses_kernel_port_names() {
        for (name, bus, chain) in [
            ("usb1-port3", "001", vec![3]),
            ("1-3-port5", "001", vec![3, 5]),
            ("2-7.4-port2", "002", vec![7, 4, 2]),
        ] {
            assert_eq!(
                parse_port_name(name),
                Some(Topology {
                    bus: bus.into(),
                    port_chain: chain
                })
            );
        }
        for name in [
            "1-3:1.0",
            "1-3-port0",
            "1-0-port2",
            "usb0-port2",
            "1-3-port256",
            "1-3-port-2",
            "2-7..4-port2",
        ] {
            assert_eq!(parse_port_name(name), None, "{name}");
        }
    }

    #[test]
    fn reads_the_reciprocal_links_of_a_hubs_upstream_port() {
        use std::os::unix::fs::symlink;
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let hub = root.join("1-3");
        let host2 = root.join("usb1/1-0:1.0/usb1-port3");
        let host3 = root.join("usb2/2-0:1.0/usb2-port7");
        for path in [&hub, &host2, &host3] {
            fs::create_dir_all(path).unwrap();
        }
        symlink(&host2, hub.join("port")).unwrap();
        symlink(&host3, host2.join("peer")).unwrap();
        symlink(&host2, host3.join("peer")).unwrap();
        let ports = upstream_ports(&hub).unwrap();
        assert_eq!(
            super::super::companion(&parse_port_name("usb1-port3").unwrap(), &ports),
            super::super::Companion::Mapped {
                topology: parse_port_name("usb2-port7").unwrap()
            }
        );
        fs::remove_file(host2.join("peer")).unwrap();
        assert_eq!(
            super::super::companion(
                &parse_port_name("usb1-port3").unwrap(),
                &upstream_ports(&hub).unwrap()
            ),
            super::super::Companion::Unavailable
        );
    }
}
