mod network;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(target_os = "macos")]
pub(super) use platform::broker;
#[cfg(target_os = "linux")]
pub(super) use platform::prepare_usb;

use std::{
    collections::HashSet,
    io::{self, Read, Write},
    net::Ipv4Addr,
    os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd},
    sync::Arc,
};

use anyhow::{Context, Result, bail, ensure};
use nix::{
    errno::Errno,
    ifaddrs::getifaddrs,
    poll::{PollFd, PollFlags, PollTimeout, poll},
    sys::resource::{Resource, getrlimit, setrlimit},
    sys::socket::{
        MsgFlags, SockType, SockaddrStorage, UnixAddr, getpeername, getsockopt, recv, sockopt,
    },
};
use pcap::{Active, Capture, Direction, Error, Linktype};
use pktkit::{Frame, MacAddr};

use network::{Gateway, unicast};

pub(super) enum Link<'a> {
    /// The host's network interface for a target's USB device, and the
    /// host's ID for that attachment.
    Interface { name: &'a str, target: u64 },
    /// One Ethernet frame per socket message.
    #[cfg(target_os = "linux")]
    Tunnel(OwnedFd),
}

/// The connected frame socket inherited from the agent.
pub(super) fn frame_socket() -> Result<OwnedFd> {
    getpeername::<UnixAddr>(3).context("descriptor 3 must be a connected Unix frame socket")?;
    // SAFETY: getpeername validated the inherited descriptor above.
    let fd = unsafe { BorrowedFd::borrow_raw(3) };
    #[cfg(target_os = "macos")]
    let expected = SockType::Datagram;
    #[cfg(target_os = "linux")]
    let expected = SockType::SeqPacket;
    ensure!(
        getsockopt(&fd, sockopt::SockType)? == expected,
        "invalid frame socket type"
    );
    // SAFETY: descriptor 3 was passed to the worker for its exclusive use.
    Ok(unsafe { OwnedFd::from_raw_fd(3) })
}

enum Frames {
    Capture(Capture<Active>),
    Socket(OwnedFd, Vec<u8>),
}

enum Next<'a> {
    Frame(&'a [u8]),
    Skipped,
    Drained,
    Closed,
}

/// A Darwin datagram socket records ECONNRESET on peer close but may leave an
/// already sleeping poll blocked. On timeout the caller probes the frame source.
fn poll_frames(fds: &mut [PollFd<'_>], buffered: bool) -> Result<bool> {
    let timeout = if buffered {
        PollTimeout::ZERO
    } else if cfg!(target_os = "macos") {
        PollTimeout::from(1000u16)
    } else {
        PollTimeout::NONE
    };
    loop {
        match poll(fds, timeout) {
            Ok(count) => return Ok(count == 0),
            Err(Errno::EINTR) => continue,
            Err(err) => return Err(err.into()),
        }
    }
}

impl Frames {
    fn socket(fd: OwnedFd) -> Result<Self> {
        use nix::fcntl::{FcntlArg, OFlag, fcntl};
        let flags = OFlag::from_bits_retain(fcntl(&fd, FcntlArg::F_GETFL)?);
        fcntl(&fd, FcntlArg::F_SETFL(flags | OFlag::O_NONBLOCK))?;
        Ok(Self::Socket(fd, vec![0; 0x10000]))
    }

    fn worker_socket(fd: OwnedFd) -> Result<(Self, OwnedFd)> {
        let tx = fd.try_clone()?;
        Ok((Self::socket(fd)?, tx))
    }

    fn as_fd(&self) -> BorrowedFd<'_> {
        match self {
            Self::Capture(capture) => capture.as_fd(),
            Self::Socket(socket, _) => socket.as_fd(),
        }
    }

    fn next(&mut self) -> Result<Next<'_>> {
        match self {
            Self::Capture(capture) => match capture.next_packet() {
                Ok(packet) if packet.header.caplen == packet.header.len => {
                    Ok(Next::Frame(packet.data))
                }
                Ok(_) => Ok(Next::Skipped),
                Err(Error::TimeoutExpired) => Ok(Next::Drained),
                Err(err) => bail!("read USB Ethernet: {err}"),
            },
            Self::Socket(socket, buffer) => {
                match recv(socket.as_raw_fd(), buffer, MsgFlags::MSG_DONTWAIT) {
                    Ok(0) | Err(Errno::ECONNRESET) => Ok(Next::Closed),
                    Ok(size) => Ok(Next::Frame(&buffer[..size])),
                    Err(Errno::EAGAIN | Errno::EINTR) => Ok(Next::Drained),
                    Err(err) => bail!("read the agent's frames: {err}"),
                }
            }
        }
    }
}

fn write_frame(fd: BorrowedFd<'_>, frame: &[u8]) -> io::Result<()> {
    loop {
        match nix::unistd::write(fd, frame) {
            Ok(size) if size == frame.len() => return Ok(()),
            Ok(_) => return Err(io::Error::other("short Ethernet frame write")),
            Err(Errno::EINTR) => continue,
            // A full transmit queue drops a frame, as on physical Ethernet.
            Err(Errno::EAGAIN | Errno::ENOBUFS) => return Ok(()),
            Err(err) => return Err(err.into()),
        }
    }
}

struct Addresses {
    mac: MacAddr,
    host: HashSet<Ipv4Addr>,
}

impl Addresses {
    /// The host's station address exists only on a physical interface.
    fn read(interface: Option<&str>) -> Result<Self> {
        let mut mac = None;
        let mut host = HashSet::new();
        for interface_addrs in getifaddrs()? {
            if Some(interface_addrs.interface_name.as_str()) == interface
                && let Some(addr) = interface_addrs
                    .address
                    .as_ref()
                    .and_then(SockaddrStorage::as_link_addr)
            {
                mac = addr.addr().map(MacAddr::new);
            }
            for addr in [interface_addrs.address, interface_addrs.broadcast]
                .into_iter()
                .flatten()
            {
                if let Some(v4) = addr.as_sockaddr_in() {
                    host.insert(v4.ip());
                }
            }
        }
        let mac = match interface {
            Some(_) => mac.context("USB Ethernet interface disappeared")?,
            None => MacAddr::zero(),
        };
        Ok(Self { mac, host })
    }
}

fn verify_attachment(link: &str, id: u64) -> Result<()> {
    ensure!(
        iasis::topology::ncm_interfaces()?
            .get(&id)
            .is_some_and(|iface| iface == link),
        "USB network attachment changed"
    );
    Ok(())
}

fn capture(link: &str) -> Result<Capture<Active>> {
    let device = Capture::from_device(link)?;
    // USB 3 bursts can fill Darwin's default BPF buffer before the relay runs.
    #[cfg(target_os = "macos")]
    let device = device.buffer_size(4 * 1024 * 1024);
    let result = device
        .promisc(true)
        .snaplen(65535)
        .immediate_mode(true)
        .timeout(10)
        .open();
    let mut rx = result.map_err(|err| {
        let message = err.to_string().to_ascii_lowercase();
        if message.contains("permission") || message.contains("operation not permitted") {
            anyhow::anyhow!("{}", platform::CAPTURE_PERMISSION)
        } else {
            anyhow::Error::new(err).context(format!("open {link}"))
        }
    })?;
    ensure!(
        rx.get_datalink() == Linktype::ETHERNET,
        "USB capture requires Ethernet"
    );
    rx.direction(Direction::In)?;
    rx.filter("arp or ip", true)?;
    Ok(rx.setnonblock()?)
}

pub(super) fn run(link: Link, network: Ipv4Addr, dns: Ipv4Addr) -> Result<()> {
    ensure!(
        network.octets()[3] == 0 && unicast(network),
        "invalid IPv4 /24 network"
    );
    let interface = match &link {
        Link::Interface { name, target } => Some((*name, *target)),
        #[cfg(target_os = "linux")]
        Link::Tunnel(_) => None,
    };
    if let Some((name, target)) = interface {
        verify_attachment(name, target)?;
    }
    // A login agent inherits 256 descriptors. One enrolling Mac can open more
    // concurrent DNS, QUIC and TCP flows than that on its own.
    let resource = Resource::RLIMIT_NOFILE;
    let (soft, hard) = getrlimit(resource)?;
    let wanted = hard.min(4096);
    if soft < wanted {
        setrlimit(resource, wanted, hard).context("allow concurrent USB network connections")?;
    }
    let routes = platform::address_monitor()?;
    let mut addresses = Addresses::read(interface.map(|(name, _)| name))?;
    ensure!(
        unicast(dns) && !addresses.host.contains(&dns),
        "USB internet sharing needs a reachable IPv4 DNS server"
    );
    let (mut frames, tx) = match link {
        Link::Interface { name, target } => {
            #[cfg(target_os = "linux")]
            let pair = {
                let (rx, tx) = platform::open_link(name, target)?;
                (Frames::Capture(rx), tx)
            };
            #[cfg(target_os = "macos")]
            let pair = Frames::worker_socket(frame_socket()?)?;
            verify_attachment(name, target)?;
            pair
        }
        #[cfg(target_os = "linux")]
        Link::Tunnel(socket) => Frames::worker_socket(socket)?,
    };
    let output = Arc::new(move |frame: &Frame| {
        if let Err(err) = write_frame(tx.as_fd(), frame.as_bytes()) {
            log::error!("USB Ethernet write failed: {err}");
            std::process::exit(1);
        }
        Ok(())
    });
    let mut gateway = Gateway::new(network, dns, addresses.mac, output)?;
    let mut owner = io::stdin().lock();
    let _awake = iasis::awake::hold(&format!("USB internet sharing on {network}/24"));
    println!("READY");
    io::stdout().flush()?;

    let mut buffered = false;
    loop {
        let mut fds = [owner.as_fd(), routes.as_fd(), frames.as_fd()]
            .map(|fd| PollFd::new(fd, PollFlags::POLLIN));
        let idle = poll_frames(&mut fds, buffered)?;
        let [stdin_ready, routes_ready, received] = fds.map(|fd| fd.any().unwrap_or(true));
        if stdin_ready && owner.read(&mut [0; 64])? == 0 {
            return Ok(());
        }
        if routes_ready {
            let mut message = [0u8; 4096];
            let size = recv(routes.as_raw_fd(), &mut message, MsgFlags::empty())?;
            ensure!(size >= 4, "lost interface address monitor");
            if platform::addresses_changed(&message[..size]) {
                addresses = Addresses::read(interface.map(|(name, _)| name))?;
            }
        }
        if received || buffered || idle {
            // Bound each batch so an unplug or parent exit is observed even on a busy link.
            buffered = true;
            for _ in 0..64 {
                match frames.next()? {
                    Next::Frame(frame) => {
                        gateway.receive(Frame::from_slice(frame), &addresses.host)?;
                    }
                    Next::Skipped => {}
                    Next::Drained => {
                        buffered = false;
                        break;
                    }
                    Next::Closed => return Ok(()),
                }
            }
        }
    }
}
