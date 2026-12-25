use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
    thread,
    time::{Duration, Instant},
};

#[path = "../../topology/container_id.rs"]
mod bos;

const USB2: (&str, &str) = ("0424", "4206");
const SUPERSPEED: (&str, &str) = ("0424", "7206");

pub(super) fn run() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let (Some(path), Some(address), None) = (args.next(), args.next(), args.next()) else {
        return ExitCode::FAILURE;
    };
    let Some(address) = address.to_str().and_then(|s| s.parse::<u8>().ok()) else {
        return ExitCode::FAILURE;
    };
    let Ok(path) = fs::canonicalize(Path::new(&path)) else {
        return ExitCode::FAILURE;
    };
    if !path.starts_with("/sys/devices") {
        return ExitCode::FAILURE;
    }
    // The captured early USB 2 target preceded management by about 1 s. Wait on sysfs, which
    // the kernel populates independently of this device's pending udev add event.
    if wait_for_owner(
        &path,
        address,
        Path::new("/sys/bus/usb/devices"),
        Duration::from_secs(2),
    ) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn attribute(path: &Path, name: &str) -> Option<String> {
    let value = fs::read_to_string(path.join(name)).ok()?;
    Some(value.trim_end().to_owned())
}

fn has_ids(path: &Path, (vendor, product): (&str, &str)) -> bool {
    attribute(path, "idVendor").as_deref() == Some(vendor)
        && attribute(path, "idProduct").as_deref() == Some(product)
}

fn has_management(hub: &Path) -> bool {
    let Some(name) = hub.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let management = hub.join(format!("{name}.6"));
    has_ids(&management, ("1209", "0001"))
        && attribute(&management, "product").as_deref() == Some("Iasis")
        && attribute(&management, "serial").is_some_and(|serial| {
            serial.len() == 16 && serial.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
}

fn container(hub: &Path) -> Option<[u8; 16]> {
    bos::container_id(&fs::read(hub.join("bos_descriptors")).ok()?)
}

fn usb2_companion(superspeed: &Path, usb_devices: &Path) -> Option<PathBuf> {
    if let Ok(peer) = fs::canonicalize(superspeed.join("port/peer")) {
        if fs::canonicalize(peer.join("peer")).ok()?
            != fs::canonicalize(superspeed.join("port")).ok()?
        {
            return None;
        }
        let usb2 = fs::canonicalize(peer.join("device")).ok()?;
        if !has_ids(&usb2, USB2) {
            return None;
        }
        if let (Some(usb2_id), Some(ss_id)) = (container(&usb2), container(superspeed))
            && usb2_id != ss_id
        {
            return None;
        }
        return Some(usb2);
    }

    // Separate controllers can expose the two functions without a kernel peer link. Require
    // exactly one function of each kind with the same Container ID across the USB buses.
    let id = container(superspeed)?;
    let mut usb2 = None;
    for entry in fs::read_dir(usb_devices).ok()? {
        let path = fs::canonicalize(entry.ok()?.path()).ok();
        let Some(path) = path.filter(|path| path != superspeed) else {
            continue;
        };
        if (has_ids(&path, USB2) || has_ids(&path, SUPERSPEED)) && container(&path) == Some(id) {
            if usb2.is_some() || !has_ids(&path, USB2) {
                return None;
            }
            usb2 = Some(path);
        }
    }
    // A peer reported by the USB 2 side alone does not agree with this pairing.
    usb2.filter(|hub| fs::read_link(hub.join("port/peer")).is_err())
}

fn wait_for_owner(path: &Path, address: u8, usb_devices: &Path, timeout: Duration) -> bool {
    let candidates: Vec<_> = path
        .ancestors()
        .zip(path.ancestors().skip(1))
        .filter(|(child, _)| {
            // A USB device's devpath ends in the port relative to its immediate hub.
            matches!(
                attribute(child, "devpath").and_then(|path| path.rsplit('.').next()?.parse().ok()),
                Some(1_u8..=5)
            )
        })
        .filter_map(|(_, hub)| {
            if has_ids(hub, USB2) {
                Some((hub, false))
            } else if has_ids(hub, SUPERSPEED) {
                Some((hub, true))
            } else {
                None
            }
        })
        .collect();
    if candidates.is_empty() {
        return false;
    }

    let start = Instant::now();
    loop {
        if attribute(path, "devnum").and_then(|value| value.parse().ok()) != Some(address) {
            return false;
        }
        if candidates.iter().any(|(hub, superspeed)| {
            if *superspeed {
                usb2_companion(hub, usb_devices).is_some_and(|usb2| has_management(&usb2))
            } else {
                has_management(hub)
            }
        }) {
            return true;
        }
        let Some(remaining) = timeout.checked_sub(start.elapsed()) else {
            return false;
        };
        thread::sleep(remaining.min(Duration::from_millis(50)));
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    struct Tree {
        root: tempfile::TempDir,
        devices: PathBuf,
    }

    impl Tree {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let devices = root.path().join("bus/usb/devices");
            fs::create_dir_all(&devices).unwrap();
            Self { root, devices }
        }

        fn usb(&self, path: &str, ids: (&str, &str)) -> PathBuf {
            let path = self.root.path().join("devices").join(path);
            fs::create_dir_all(&path).unwrap();
            let name = path.file_name().unwrap().to_str().unwrap();
            let devpath = name.split_once('-').unwrap().1;
            for (attr, value) in [
                ("idVendor", ids.0),
                ("idProduct", ids.1),
                ("devpath", devpath),
                ("devnum", "9"),
            ] {
                fs::write(path.join(attr), format!("{value}\n")).unwrap();
            }
            symlink(&path, self.devices.join(name)).unwrap();
            fs::canonicalize(path).unwrap()
        }

        fn owns(&self, target: &Path) -> bool {
            wait_for_owner(target, 9, &self.devices, Duration::ZERO)
        }
    }

    const APPLE: (&str, &str) = ("05ac", "12ac");
    const MANAGEMENT: (&str, &str) = ("1209", "0001");

    fn management(path: &Path) {
        fs::write(path.join("serial"), "817a23bd502453b4\n").unwrap();
        fs::write(path.join("product"), "Iasis\n").unwrap();
    }

    fn set_container(path: &Path, id: u8) {
        let mut bos = vec![5, 0x0f, 25, 0, 1, 20, 0x10, 0x04, 0];
        bos.extend([id; 16]);
        fs::write(path.join("bos_descriptors"), bos).unwrap();
    }

    #[test]
    fn claims_only_external_branches_of_an_identified_usb2_hub() {
        let tree = Tree::new();
        tree.usb("xhci/usb3/3-3", USB2);
        let early = tree.usb("xhci/usb3/3-3/3-3.2", APPLE);
        tree.usb("xhci/usb3/3-5", USB2);
        let unrelated = tree.usb("xhci/usb3/3-5/3-5.2", APPLE);
        let board = tree.usb("xhci/usb3/3-3/3-3.6", MANAGEMENT);
        assert!(!tree.owns(&early));
        assert!(!tree.owns(&unrelated));

        management(&board);
        tree.usb("xhci/usb3/3-3/3-3.4", ("1234", "5678"));
        let nested = tree.usb("xhci/usb3/3-3/3-3.4/3-3.4.7", APPLE);
        tree.usb("xhci/usb3/3-3/3-3.7", ("0424", "7240"));
        let internal = tree.usb("xhci/usb3/3-3/3-3.7/3-3.7.1", APPLE);
        let bootloader = tree.usb("xhci/usb3/3-5/3-5.6", ("2e8a", "000f"));
        management(&bootloader);
        assert!(tree.owns(&early));
        assert!(tree.owns(&nested));
        assert!(!tree.owns(&internal));
        assert!(!tree.owns(&unrelated));
        assert!(!wait_for_owner(&early, 10, &tree.devices, Duration::ZERO));

        fs::remove_dir_all(&board).unwrap();
        assert!(!tree.owns(&early));
    }

    #[test]
    fn claims_nested_superspeed_targets_using_a_unique_container_pair() {
        let tree = Tree::new();
        let usb2 = tree.usb("xhci/usb3/3-3", USB2);
        let ss = tree.usb("thunderbolt/usb2/2-1", SUPERSPEED);
        let nested = tree.usb("thunderbolt/usb2/2-1/2-1.4", ("1234", "5678"));
        let target = tree.usb("thunderbolt/usb2/2-1/2-1.4/2-1.4.2", APPLE);
        let generic = tree.usb("thunderbolt/usb2/2-2", SUPERSPEED);
        let unrelated = tree.usb("thunderbolt/usb2/2-2/2-2.2", APPLE);
        assert_eq!(target.parent(), Some(nested.as_path()));
        set_container(&usb2, 1);
        set_container(&ss, 1);
        set_container(&generic, 2);
        assert!(!tree.owns(&target));

        management(&tree.usb("xhci/usb3/3-3/3-3.6", MANAGEMENT));
        assert!(tree.owns(&target));
        assert!(!tree.owns(&unrelated));

        set_container(&generic, 1);
        assert!(!tree.owns(&target));
        assert!(!tree.owns(&unrelated));
    }

    #[test]
    fn reciprocal_peer_ports_pair_a_nested_iasis_without_bos_descriptors() {
        let tree = Tree::new();
        tree.usb("xhci/usb3/3-3", USB2);
        tree.usb("xhci/usb2/2-1", SUPERSPEED);
        let usb2 = tree.usb("xhci/usb3/3-3/3-3.4", USB2);
        let ss = tree.usb("xhci/usb2/2-1/2-1.4", SUPERSPEED);
        let usb2_port = usb2.parent().unwrap().join("3-3:1.0/3-3-port4");
        let ss_port = ss.parent().unwrap().join("2-1:1.0/2-1-port4");
        for (hub, port) in [(&usb2, &usb2_port), (&ss, &ss_port)] {
            fs::create_dir_all(port).unwrap();
            symlink(port, hub.join("port")).unwrap();
            symlink(hub, port.join("device")).unwrap();
        }
        symlink(&usb2_port, ss_port.join("peer")).unwrap();
        management(&tree.usb("xhci/usb3/3-3/3-3.4/3-3.4.6", MANAGEMENT));
        let target = tree.usb("xhci/usb2/2-1/2-1.4/2-1.4.1", APPLE);
        let sibling = tree.usb("xhci/usb2/2-1/2-1.1", APPLE);
        assert!(!tree.owns(&target));

        symlink(&ss_port, usb2_port.join("peer")).unwrap();
        assert!(tree.owns(&target));
        assert!(!tree.owns(&sibling));

        set_container(&ss, 1);
        set_container(&usb2, 2);
        assert!(!tree.owns(&target));
    }
}
