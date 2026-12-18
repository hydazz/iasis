//! Linux host support for Macs that expose USB through an Apple Debug USB RSM tunnel. Channel
//! 3 presents a virtual controller with one downstream device. Its public NCM interface
//! carries gateway frames. KIS replies share endpoints, so a restore job must take exclusive
//! ownership of the device before sending DFU.

mod kis;
mod rsm;
mod vhci;

use std::{
    collections::BTreeMap,
    os::fd::{AsFd, AsRawFd, OwnedFd},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use iasis_protocol::Port;
use nix::{
    errno::Errno,
    poll::{PollFd, PollFlags, PollTimeout, poll},
    sys::socket::{AddressFamily, MsgFlags, SockFlag, SockType, recv, send, socketpair},
};
use nusb::{DeviceInfo, descriptors::ConfigurationDescriptor};

use crate::{
    host::Work,
    identity::AppleDevice,
    logging::hub_port,
    topology::{Attachment, Snapshot, Speed, UsbDevice},
    watch::Watch,
};

const PROBE: Duration = Duration::from_secs(2);
const OTHER: Duration = Duration::from_secs(30);
const ALIVE: Duration = Duration::from_secs(1);
/// Poll the ring less often after the link goes quiet. Outgoing gateway frames wake it
/// immediately.
const MIN_WAIT: Duration = Duration::from_millis(1);
const MAX_WAIT: Duration = Duration::from_millis(8);
const QUIET: Duration = Duration::from_secs(1);
const QUIET_WAIT: Duration = Duration::from_millis(40);
const BATCH: usize = 0xf000;

/// A tunnelled USB device belongs to a single RSM session.
pub(crate) struct Session {
    id: u64,
    device: UsbDevice,
    network: bool,
    gateway: Mutex<Option<OwnedFd>>,
}

impl PartialEq for Session {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "tunnel session {}", self.id)
    }
}

impl Session {
    pub(crate) fn network(&self) -> bool {
        self.network
    }

    /// Return a frame-oriented socket and close the previous gateway connection.
    pub(crate) fn attach(&self) -> Result<OwnedFd> {
        let (ours, theirs) = socketpair(
            AddressFamily::Unix,
            SockType::SeqPacket,
            None,
            SockFlag::SOCK_CLOEXEC,
        )?;
        *self.gateway.lock().unwrap() = Some(ours);
        Ok(theirs)
    }
}

#[derive(Default)]
struct State {
    stop: AtomicBool,
    session: Mutex<Option<Arc<Session>>>,
    identity: OnceLock<AppleDevice>,
}

struct Handle {
    port: Port,
    state: Arc<State>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(crate) struct Tunnels {
    changes: Arc<Watch>,
    work: Arc<Work>,
    version: Arc<AtomicU64>,
    sessions: Arc<AtomicU64>,
    tunnels: Mutex<BTreeMap<Attachment, Handle>>,
}

impl Tunnels {
    pub(crate) fn new(changes: Arc<Watch>, work: Arc<Work>) -> Self {
        Self {
            changes,
            work,
            version: Arc::default(),
            sessions: Arc::default(),
            tunnels: Mutex::default(),
        }
    }

    pub(crate) fn version(&self) -> u64 {
        self.version.load(Ordering::Relaxed)
    }

    /// Check otherwise empty Debug USB attachments for a tunnelled Mac.
    pub(crate) fn follow(&self, snapshot: &Snapshot) {
        let mut wanted = BTreeMap::new();
        for slot in &snapshot.ports {
            let [debug] = slot.devices.as_slice() else {
                continue;
            };
            if !slot.debug_usb() {
                continue;
            }
            if let Some(info) = &debug.info {
                wanted.insert(
                    debug.attachment.clone(),
                    (slot.port, info.clone(), debug.clone()),
                );
            }
        }
        let mut tunnels = self.tunnels.lock().unwrap();
        let (kept, ended) = std::mem::take(&mut *tunnels)
            .into_iter()
            .partition(|(key, _)| wanted.contains_key(key));
        *tunnels = kept;
        for (key, (port, info, debug)) in wanted {
            tunnels
                .entry(key)
                .or_insert_with(|| self.start(port, info, debug));
        }
        drop(tunnels);
        // Threads stop outside the lock.
        drop::<BTreeMap<_, _>>(ended);
    }

    fn start(&self, port: Port, info: DeviceInfo, debug: UsbDevice) -> Handle {
        let state = Arc::new(State::default());
        let tunnel = Tunnel {
            state: state.clone(),
            port,
            info,
            debug,
            sessions: self.sessions.clone(),
            work: self.work.clone(),
            version: self.version.clone(),
            changes: self.changes.clone(),
        };
        let thread = thread::Builder::new()
            .name(format!("tunnel-{}", port.number()))
            .spawn(move || tunnel.run())
            .expect("start a tunnel thread");
        Handle {
            port,
            state,
            thread: Some(thread),
        }
    }

    /// Publish a tunnel device only while the original KIS enumeration is present.
    pub(crate) fn present(&self, snapshot: &mut Snapshot) {
        for (key, handle) in self.tunnels.lock().unwrap().iter() {
            let slot = &mut snapshot.ports[handle.port.index()];
            if let Some(apple) = handle.state.identity.get()
                && let Some(debug) = slot
                    .devices
                    .iter_mut()
                    .find(|device| device.is_debug_usb() && device.attachment == *key)
            {
                debug.apple = Some(apple.clone());
            }
            let Some(session) = handle.state.session.lock().unwrap().clone() else {
                continue;
            };
            let carried = slot
                .devices
                .iter()
                .any(|device| device.is_debug_usb() && device.attachment == *key);
            if carried
                && !slot
                    .devices
                    .iter()
                    .any(|d| d.topology == session.device.topology)
            {
                slot.devices.push(session.device.clone());
            }
        }
    }

    pub(crate) fn session(&self, device: &UsbDevice) -> Option<Arc<Session>> {
        self.tunnels.lock().unwrap().values().find_map(|handle| {
            let session = handle.state.session.lock().unwrap().clone()?;
            (session.device.attachment == device.attachment).then_some(session)
        })
    }
}

enum Ended {
    Dfu(AppleDevice),
    Nothing,
    Other,
    Stopped,
}

struct Tunnel {
    state: Arc<State>,
    port: Port,
    info: DeviceInfo,
    debug: UsbDevice,
    sessions: Arc<AtomicU64>,
    work: Arc<Work>,
    version: Arc<AtomicU64>,
    changes: Arc<Watch>,
}

impl Tunnel {
    /// A restore job owns the port across all of its retries.
    fn taken(&self) -> bool {
        self.work.taken(self.port)
    }

    fn stopped(&self) -> bool {
        self.state.stop.load(Ordering::Relaxed) || self.taken()
    }

    fn publish(&self, session: Option<Arc<Session>>) {
        let mut published = self.state.session.lock().unwrap();
        if published.is_none() && session.is_none() {
            return;
        }
        *published = session;
        drop(published);
        self.version.fetch_add(1, Ordering::Relaxed);
        self.changes.changed();
    }

    fn run(self) {
        let mut reported = None;
        while !self.state.stop.load(Ordering::Relaxed) {
            let result = if self.taken() {
                Ok(Ended::Stopped)
            } else {
                self.serve()
            };
            self.publish(None);
            if let Ok(Ended::Dfu(apple)) = result {
                // Keep the identity for this tunnel without polling a Mac in DFU.
                self.state.identity.set(apple).unwrap();
                self.version.fetch_add(1, Ordering::Relaxed);
                self.changes.changed();
                return;
            }
            let wait = match &result {
                Ok(Ended::Other) => OTHER,
                _ => PROBE,
            };
            let problem = result.err().map(|error| format!("{error:#}"));
            if let Some(problem) = problem.as_ref().filter(|_| problem != reported) {
                let port = hub_port(self.work.hub, self.port);
                log::warn!("{port}: Debug USB tunnel: {problem}");
            }
            reported = problem;
            let until = Instant::now() + wait;
            while Instant::now() < until && !self.state.stop.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(100));
            }
        }
    }

    /// Claim KIS to serve a running Mac, or read its identity if already in DFU.
    fn serve(&self) -> Result<Ended> {
        let Some(_held) = self.work.tunnel(self.port) else {
            return Ok(Ended::Stopped);
        };
        // USB persist can keep the same address across a Mac swap during sleep.
        // A new tunnel must ask the endpoint before choosing DFU or RSM.
        let read = restorekit::device::from_usb_uncached(&self.info);
        if self.stopped() {
            return Ok(Ended::Stopped);
        }
        if !read.debug_usb_not_in_dfu() {
            return Ok(AppleDevice::from_kis(read).map_or(Ended::Nothing, Ended::Dfu));
        }
        let mut kis = kis::Kis::open(&self.info)?;
        let block = rsm::doorbells(&mut kis)?;
        let Some((index, _)) = rsm::channels(&block).find(|&(_, kind)| kind == 3) else {
            return Ok(Ended::Nothing);
        };
        let channel = rsm::Channel::open(&block, index).context("invalid RSM channel")?;
        let (mut controller, device) = vhci::Controller::open(kis, channel)?;
        // A restore OS exposes its own direct USB device.
        if restorekit::device::describe(device.vendor, device.product, "").mode
            != restorekit::UsbMode::Booted
        {
            controller.close();
            return Ok(Ended::Other);
        }
        let bytes = controller.configuration()?;
        let control = ConfigurationDescriptor::new(&bytes).and_then(|config| {
            crate::sharing::apple::public_ncm_control(device.vendor, device.product, &config)
        });
        if let Some(control) = control {
            controller.connect(&bytes, control)?;
        }
        let session = Arc::new(self.session(&device, control.is_some()));
        let model = session.device.apple.as_ref().and_then(|a| a.model.clone());
        log::info!(
            "{}: {} running behind Debug USB",
            hub_port(self.work.hub, self.port),
            model.as_deref().unwrap_or("a Mac")
        );
        self.publish(Some(session.clone()));
        self.carry(&mut controller, &session)?;
        controller.close();
        Ok(Ended::Stopped)
    }

    fn session(&self, device: &vhci::Device, network: bool) -> Session {
        let id = self.sessions.fetch_add(1, Ordering::Relaxed) + 1;
        let mut topology = self.debug.topology.clone();
        topology.port_chain.push(1);
        let apple = AppleDevice::from_usb(
            device.vendor,
            device.product,
            device.release,
            device.serial.as_deref(),
        );
        let attachment = Attachment::presented(&topology, (id % 255 + 1) as u8);
        Session {
            id,
            device: UsbDevice {
                topology,
                vendor_id: device.vendor,
                product_id: device.product,
                serial_number: device.serial.clone(),
                product: device.name.clone(),
                speed: Speed::High,
                apple,
                attachment,
                info: None,
            },
            network,
            gateway: Mutex::new(None),
        }
    }

    fn carry(&self, controller: &mut vhci::Controller, session: &Session) -> Result<()> {
        let mut gateway: Option<OwnedFd> = None;
        let mut frame = vec![0; 0x8000];
        // Carry an oversized batch's last frame into the next NTB.
        let mut held: Option<Vec<u8>> = None;
        let mut wait = MIN_WAIT;
        let mut checked = Instant::now();
        let mut moved_at = Instant::now();
        loop {
            if self.stopped() {
                return Ok(());
            }
            if let Some(socket) = session.gateway.lock().unwrap().take() {
                gateway = Some(socket);
            }
            let mut moved = false;
            let mut closed = false;
            if let Some(socket) = &gateway {
                let mut drained = false;
                while controller.can_transmit() && controller.queued() < BATCH && !drained {
                    let mut ntb = controller.packer();
                    if let Some(frame) = held.take()
                        && !ntb.add(&frame)
                    {
                        continue;
                    }
                    loop {
                        match recv(socket.as_raw_fd(), &mut frame, MsgFlags::MSG_DONTWAIT) {
                            // The gateway never sends empty frames. A zero-length read means
                            // it has exited.
                            Ok(0) => closed = true,
                            Ok(n) if ntb.add(&frame[..n]) => continue,
                            Ok(n) => {
                                held = Some(frame[..n].to_vec());
                                break;
                            }
                            Err(Errno::EAGAIN | Errno::EINTR) => {}
                            Err(_) => closed = true,
                        }
                        drained = true;
                        break;
                    }
                    if !ntb.is_empty() {
                        controller.transmit(ntb);
                        moved = true;
                    }
                }
            }
            if closed {
                gateway = None;
                held = None;
            }
            let socket = gateway.as_ref().map(|socket| socket.as_raw_fd());
            moved |= controller.exchange(&mut |frame| {
                if let Some(socket) = socket {
                    // A gateway that falls behind loses frames, as a full
                    // queue on Ethernet does.
                    let _ = send(
                        socket,
                        frame,
                        MsgFlags::MSG_DONTWAIT | MsgFlags::MSG_NOSIGNAL,
                    );
                }
            })?;
            ensure!(!controller.reattached(), "the Mac's USB device re-attached");
            if moved {
                wait = MIN_WAIT;
                moved_at = Instant::now();
                continue;
            }
            if checked.elapsed() >= ALIVE {
                checked = Instant::now();
                ensure!(controller.alive()?, "the Mac's RSM channel was reset");
            }
            match &gateway {
                Some(socket) if controller.can_transmit() => {
                    let mut fds = [PollFd::new(socket.as_fd(), PollFlags::POLLIN)];
                    let timeout = PollTimeout::try_from(wait).unwrap_or(PollTimeout::NONE);
                    match poll(&mut fds, timeout) {
                        Ok(_) | Err(Errno::EINTR) => {}
                        Err(error) => return Err(error.into()),
                    }
                }
                _ => thread::sleep(wait),
            }
            let longest = if moved_at.elapsed() < QUIET {
                MAX_WAIT
            } else {
                QUIET_WAIT
            };
            wait = (wait * 2).min(longest);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Topology;

    fn debug_usb(address: u8) -> UsbDevice {
        UsbDevice {
            topology: Topology {
                bus: "003".into(),
                port_chain: vec![3, 2],
            },
            vendor_id: 0x05ac,
            product_id: 0x1881,
            serial_number: None,
            product: None,
            speed: Speed::High,
            apple: AppleDevice::from_usb(0x05ac, 0x1881, 0x400, None),
            attachment: Attachment::presented(
                &Topology {
                    bus: "003".into(),
                    port_chain: vec![3, 2],
                },
                address,
            ),
            info: None,
        }
    }

    #[test]
    fn a_kis_identity_ends_with_its_attachment_while_a_peer_stays_in_dfu() {
        use crate::identity::{AppleMode, Identity, IdentitySource, observe};

        let tunnels = Tunnels::new(Arc::default(), Arc::new(Work::new(1, Arc::default())));
        let peer = Port::ALL[0];
        let port = Port::ALL[1];
        let mut snapshot = Snapshot::vacant(&Topology {
            bus: "003".into(),
            port_chain: vec![3, 6],
        });
        let mut dfu = debug_usb(40);
        dfu.topology = snapshot.ports[peer.index()].usb2.clone();
        dfu.attachment = Attachment::presented(&dfu.topology, 40);
        dfu.product_id = 0x1227;
        dfu.apple = AppleDevice::from_usb(0x05ac, 0x1227, 0, Some("CPID:8140 BDID:64 ECID:ABCD"));
        snapshot.ports[peer.index()].devices.push(dfu);

        let debug = debug_usb(41);
        let mut apple = debug.apple.clone().unwrap();
        apple.mode = AppleMode::KisDfu;
        apple.identity = Identity::Known {
            ecid: 0x1234,
            source: IdentitySource::Kis,
        };
        let state = Arc::new(State::default());
        state.identity.set(apple).unwrap();
        tunnels.tunnels.lock().unwrap().insert(
            debug.attachment.clone(),
            Handle {
                port,
                state,
                thread: None,
            },
        );
        snapshot.ports[port.index()].devices.push(debug);
        tunnels.present(&mut snapshot);
        assert_eq!(observe(&snapshot, port).ecid, Some(0x1234));
        assert_eq!(observe(&snapshot, peer).ecid, Some(0xabcd));

        snapshot.ports[port.index()].devices = vec![debug_usb(42)];
        tunnels.present(&mut snapshot);
        assert_eq!(observe(&snapshot, port).ecid, None);
        assert_eq!(observe(&snapshot, peer).ecid, Some(0xabcd));
    }

    #[test]
    fn a_tunnelled_mac_names_the_port_while_its_debug_usb_enumeration_lasts() {
        let tunnels = Tunnels::new(Arc::default(), Arc::new(Work::new(1, Arc::default())));
        let port = Port::ALL[1];
        let debug = debug_usb(41);
        let mut device = debug.clone();
        device.topology.port_chain.push(1);
        (device.product_id, device.product) = (0x1905, Some("Mac".into()));
        device.serial_number = Some("TESTMAC025".into());
        device.apple = AppleDevice::from_usb(0x05ac, 0x1905, 0x1705, Some("TESTMAC025"));
        device.attachment = Attachment::presented(&device.topology, 2);
        let state = Arc::new(State::default());
        *state.session.lock().unwrap() = Some(Arc::new(Session {
            id: 1,
            device: device.clone(),
            network: true,
            gateway: Mutex::new(None),
        }));
        tunnels.tunnels.lock().unwrap().insert(
            debug.attachment.clone(),
            Handle {
                port,
                state,
                thread: None,
            },
        );
        let hub = Topology {
            bus: "003".into(),
            port_chain: vec![3, 6],
        };
        let mut snapshot = Snapshot::vacant(&hub);
        snapshot.ports[port.index()].devices = vec![debug.clone()];
        tunnels.present(&mut snapshot);
        let target = snapshot.target(port).unwrap();
        assert_eq!(target.product_id, 0x1905);
        let apple = target.apple.as_ref().unwrap();
        assert_eq!(
            (apple.model.as_deref(), apple.ecid()),
            (Some("Mac17,5"), None)
        );
        assert!(tunnels.session(target).is_some_and(|s| s.network()));

        // Re-enumeration invalidates the tunnel session.
        let mut snapshot = Snapshot::vacant(&hub);
        snapshot.ports[port.index()].devices = vec![debug_usb(42)];
        tunnels.present(&mut snapshot);
        assert_eq!(snapshot.ports[port.index()].devices.len(), 1);
    }
}
