use std::{
    collections::BTreeMap,
    ffi::{CStr, CString, c_char, c_int},
    io,
};

use core_foundation::{
    base::{CFType, TCFType},
    number::CFNumber,
    string::CFString,
};
use io_kit_sys::{
    IOIteratorNext, IOObjectRelease, IORegistryEntryCreateCFProperty, IORegistryEntryGetPath,
    IORegistryEntryIDMatching, IOServiceGetMatchingService, IOServiceGetMatchingServices,
    IOServiceMatching, types::io_object_t,
};

use super::HostPort;
use crate::Topology;

struct Object(io_object_t);

impl Drop for Object {
    fn drop(&mut self) {
        // IOKit matching/iterator APIs transfer one object reference.
        unsafe {
            IOObjectRelease(self.0);
        }
    }
}

pub(crate) fn host_serial() -> Option<&'static str> {
    static SERIAL: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    SERIAL
        .get_or_init(|| {
            let platform = unsafe {
                IOServiceGetMatchingService(
                    0,
                    IOServiceMatching(c"IOPlatformExpertDevice".as_ptr()),
                )
            };
            (platform != 0)
                .then(|| Object(platform))
                .and_then(|entry| string_property(&entry, "IOPlatformSerialNumber"))
        })
        .as_deref()
}

pub(super) fn host(devices: &[nusb::DeviceInfo]) -> io::Result<super::Host> {
    let containers = devices
        .iter()
        .filter(|device| device.class() == 0x09)
        .filter_map(|device| {
            let matching = unsafe { IORegistryEntryIDMatching(device.registry_entry_id()) };
            let entry = unsafe { IOServiceGetMatchingService(0, matching) };
            if entry == 0 {
                return None;
            }
            let value = string_property(&Object(entry), "kUSBContainerID")?;
            Some((location_id(device.location_id())?, container_id(&value)?))
        })
        .collect();
    Ok(super::Host {
        ports: ports()?,
        containers,
    })
}

fn container_id(value: &str) -> Option<[u8; 16]> {
    unsafe extern "C" {
        fn uuid_parse(input: *const c_char, output: *mut u8) -> c_int;
    }
    let input = CString::new(value).ok()?;
    let mut bytes = [0; 16];
    let result = unsafe { uuid_parse(input.as_ptr(), bytes.as_mut_ptr()) };
    (result == 0 && bytes != [0; 16]).then_some(bytes)
}

fn ports() -> io::Result<Vec<HostPort>> {
    let mut iterator = 0;
    // IOServiceGetMatchingServices consumes the matching dictionary.
    let result = unsafe {
        IOServiceGetMatchingServices(
            0,
            IOServiceMatching(c"AppleUSBHostPort".as_ptr()),
            &mut iterator,
        )
    };
    if result != 0 {
        return Err(failed("IOKit port enumeration", result));
    }
    let iterator = Object(iterator);
    let mut ports = Vec::new();
    loop {
        let entry = unsafe { IOIteratorNext(iterator.0) };
        if entry == 0 {
            break;
        }
        let entry = Object(entry);
        let Some(location) = property(&entry, "locationID")
            .and_then(|v| v.downcast_into::<CFNumber>())
            .and_then(|n| n.to_i64())
            .and_then(|n| u32::try_from(n).ok())
        else {
            continue;
        };
        let Some(topology) = location_id(location) else {
            continue;
        };
        let peer = string_property(&entry, "UsbProtocolCompanion (3.x)")
            .or_else(|| string_property(&entry, "UsbProtocolCompanion (2.0)"));
        let mut path = [0; 512];
        let result =
            unsafe { IORegistryEntryGetPath(entry.0, c"IOService".as_ptr(), path.as_mut_ptr()) };
        if result != 0 {
            return Err(failed("IOKit port path", result));
        }
        let path = unsafe { CStr::from_ptr(path.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        ports.push(HostPort {
            path,
            topology,
            peer,
        });
    }
    Ok(ports)
}

/// IOKit's codes aren't errno values.
fn failed(what: &str, code: i32) -> io::Error {
    unsafe extern "C" {
        fn mach_error_string(code: i32) -> *const std::ffi::c_char;
    }
    // SAFETY: it returns static text for every code.
    let text = unsafe { CStr::from_ptr(mach_error_string(code)) };
    io::Error::other(format!(
        "{what} failed: {} ({code:#010x})",
        text.to_string_lossy()
    ))
}

fn property(entry: &Object, key: &str) -> Option<CFType> {
    let key = CFString::new(key);
    // Read only the port's own property. Inherited parent metadata could name
    // a different connector, so IORegistryEntrySearchCFProperty is unsuitable.
    let value = unsafe {
        IORegistryEntryCreateCFProperty(entry.0, key.as_concrete_TypeRef(), std::ptr::null(), 0)
    };
    if value.is_null() {
        None
    } else {
        Some(unsafe { CFType::wrap_under_create_rule(value) })
    }
}

fn string_property(entry: &Object, key: &str) -> Option<String> {
    property(entry, key)?
        .downcast_into::<CFString>()
        .map(|s| s.to_string())
}

fn location_id(id: u32) -> Option<Topology> {
    let mut path = id << 8;
    let mut port_chain = Vec::new();
    while path != 0 {
        let port = (path >> 28) as u8;
        if port == 0 {
            return None;
        }
        port_chain.push(port);
        path <<= 4;
    }
    if port_chain.is_empty() {
        return None;
    }
    Some(Topology {
        bus: format!("{:02x}", id >> 24),
        port_chain,
    })
}

pub fn ncm_interfaces() -> io::Result<BTreeMap<u64, String>> {
    use io_kit_sys::{
        IOObjectConformsTo, IORegistryEntryGetParentEntry, IORegistryEntryGetRegistryEntryID,
    };
    let parent = |object: &Object| {
        let mut parent = 0;
        (unsafe { IORegistryEntryGetParentEntry(object.0, c"IOService".as_ptr(), &mut parent) }
            == 0)
            .then(|| Object(parent))
    };
    let mut iterator = 0;
    let result = unsafe {
        IOServiceGetMatchingServices(
            0,
            IOServiceMatching(c"IOEthernetInterface".as_ptr()),
            &mut iterator,
        )
    };
    if result != 0 {
        return Err(failed("IOKit network enumeration", result));
    }
    let iterator = Object(iterator);
    let mut candidates = Vec::new();
    loop {
        let id = unsafe { IOIteratorNext(iterator.0) };
        if id == 0 {
            break;
        }
        let iface = Object(id);
        let Some(name) = string_property(&iface, "BSD Name") else {
            continue;
        };
        if !name
            .strip_prefix("en")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        let Some(mut ancestor) = parent(&iface) else {
            continue;
        };
        if unsafe { IOObjectConformsTo(ancestor.0, c"AppleUSBNCMData".as_ptr()) } == 0 {
            continue;
        }
        while let Some(next) = parent(&ancestor) {
            ancestor = next;
            if unsafe { IOObjectConformsTo(ancestor.0, c"IOUSBHostDevice".as_ptr()) } != 0 {
                let mut device_id = 0;
                if unsafe { IORegistryEntryGetRegistryEntryID(ancestor.0, &mut device_id) } == 0 {
                    candidates.push((device_id, name));
                }
                break;
            }
        }
    }
    Ok(unique_interfaces(&candidates))
}

fn unique_interfaces(candidates: &[(u64, String)]) -> BTreeMap<u64, String> {
    candidates
        .iter()
        .filter(|(device, name)| {
            candidates
                .iter()
                .filter(|(other, bsd)| other == device || bsd == name)
                .count()
                == 1
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiple_interfaces_or_owners_leave_an_attachment_unassigned() {
        let bindings = [(10, "en4"), (10, "en5"), (11, "en5"), (12, "en6")];
        assert_eq!(
            unique_interfaces(&bindings.map(|(id, name)| (id, name.into()))),
            BTreeMap::from([(12, "en6".into())]),
        );
    }

    #[test]
    fn reads_nonzero_usb_container_ids_from_iokit() {
        assert_eq!(
            container_id("00000000-0000-002e-280f-16030a000602"),
            Some(0x0000_0000_0000_002e_280f_1603_0a00_0602_u128.to_be_bytes())
        );
        assert_eq!(container_id("00000000-0000-0000-0000-000000000000"), None);
        assert_eq!(container_id("missing"), None);
    }

    #[test]
    fn reads_native_host_port_registry() {
        let ports = ports().unwrap();
        for port in &ports {
            assert!(port.path.starts_with("IOService:/"));
            assert!(!port.topology.port_chain.is_empty());
        }
    }

    #[test]
    fn an_iokit_error_gives_its_name_and_code() {
        assert_eq!(
            failed("IOKit port path", 0xe000_02c5_u32 as i32).to_string(),
            "IOKit port path failed: (iokit/common) exclusive access and device already open \
             (0xe00002c5)"
        );
    }

    #[test]
    fn parses_location_ids_from_macos_port_registry() {
        // Captured AppleUSB20/30XHCIARMPort locations on Apple silicon.
        assert_eq!(
            location_id(0x01100000),
            Some(Topology {
                bus: "01".into(),
                port_chain: vec![1]
            })
        );
        assert_eq!(
            location_id(0x01200000),
            Some(Topology {
                bus: "01".into(),
                port_chain: vec![2]
            })
        );
        assert_eq!(location_id(0x01423000).unwrap().port_chain, [4, 2, 3]);
        assert_eq!(location_id(0x01040100), None);
    }
}
