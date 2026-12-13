use std::{
    io,
    os::{
        fd::{AsFd, AsRawFd, IntoRawFd, OwnedFd},
        unix::net::UnixDatagram,
    },
    panic::catch_unwind,
    thread,
};

use anyhow::{Context, Result, bail, ensure};
use nix::{
    fcntl::{FcntlArg, OFlag, fcntl},
    libc,
    poll::{PollFd, PollFlags},
    sys::socket::{AddressFamily, SockFlag, SockType, setsockopt, socket, sockopt},
};

use super::{Frames, Next, poll_frames, write_frame};

pub(super) const CAPTURE_PERMISSION: &str =
    "The Iasis network broker needs USB packet capture permission.";
const MAX_FRAME: usize = 14 + 1500;

unsafe extern "C" {
    fn iasis_network_listen(open: extern "C" fn(u64) -> libc::c_int) -> libc::c_int;
}

pub(crate) fn broker() -> Result<()> {
    // The XPC listener calls open_frames for each authenticated request.
    let error = unsafe { iasis_network_listen(open_frames) };
    bail!(
        "USB network broker: {}",
        io::Error::from_raw_os_error(error)
    )
}

extern "C" fn open_frames(target: u64) -> libc::c_int {
    match catch_unwind(|| open_relay(target)) {
        Ok(Ok(socket)) => return socket.into_raw_fd(),
        Ok(Err(err)) => log::error!("open USB Ethernet for attachment {target}: {err:#}"),
        Err(_) => log::error!("panic opening USB Ethernet for attachment {target}"),
    }
    -1
}

fn open_relay(target: u64) -> Result<UnixDatagram> {
    let link = iasis::sharing::apple::sharing_interface(target)?;
    let capture = super::capture(&link)?;
    ensure!(
        iasis::sharing::apple::sharing_interface(target)? == link,
        "USB network attachment changed"
    );
    let fd = capture.as_fd();
    ensure!(
        fcntl(fd, FcntlArg::F_GETFL)? & OFlag::O_ACCMODE.bits() == OFlag::O_RDWR.bits(),
        "{CAPTURE_PERMISSION}"
    );
    // Preserve the virtual router's source MAC when writing on this BPF binding.
    let complete: libc::c_uint = 1;
    if unsafe { libc::ioctl(fd.as_raw_fd(), libc::BIOCSHDRCMPLT, &complete) } == -1 {
        return Err(io::Error::last_os_error()).context("set USB Ethernet source address");
    }
    start_relay(link, Frames::Capture(capture))
}

fn start_relay(link: String, wire: Frames) -> Result<UnixDatagram> {
    let (local, worker) = frame_pair()?;
    let local = Frames::socket(local.into())?;
    thread::Builder::new().name(link.clone()).spawn(move || {
        if let Err(err) = relay(wire, local) {
            log::error!("USB Ethernet relay for {link}: {err:#}");
        }
    })?;
    Ok(worker)
}

fn frame_pair() -> io::Result<(UnixDatagram, UnixDatagram)> {
    let (a, b) = UnixDatagram::pair()?;
    for socket in [&a, &b] {
        // The receive queue absorbs USB 3 bursts. On Darwin the send buffer
        // limits the size of each datagram.
        setsockopt(socket, sockopt::RcvBuf, &(8 * 1024 * 1024))?;
        setsockopt(socket, sockopt::SndBuf, &MAX_FRAME)?;
    }
    Ok((a, b))
}

/// Untagged Ethernet with the USB link's 1500-byte IPv4 MTU.
fn supported(frame: &[u8]) -> bool {
    frame.len() <= MAX_FRAME
        && match frame.get(12..14) {
            Some([0x08, 0x00]) => frame.len() >= 34,
            Some([0x08, 0x06]) => frame.len() >= 42,
            _ => false,
        }
}

fn relay(mut link: Frames, mut worker: Frames) -> Result<()> {
    let mut buffered = [false; 2];
    loop {
        let mut fds = [link.as_fd(), worker.as_fd()].map(|fd| PollFd::new(fd, PollFlags::POLLIN));
        let idle = poll_frames(&mut fds, buffered.contains(&true))?;
        let events = fds.map(|fd| fd.revents().unwrap_or(PollFlags::POLLERR));
        for (i, event) in events.into_iter().enumerate() {
            if event.contains(PollFlags::POLLHUP) || (i == 1 && event.contains(PollFlags::POLLERR))
            {
                return Ok(());
            }
            ensure!(
                !event.intersects(PollFlags::POLLERR | PollFlags::POLLNVAL),
                "frame descriptor closed: {event:?}"
            );
            if !event.contains(PollFlags::POLLIN) && !buffered[i] && !idle {
                continue;
            }
            let (source, sink) = if i == 0 {
                (&mut link, worker.as_fd())
            } else {
                (&mut worker, link.as_fd())
            };
            // libpcap can retain more packets after the BPF descriptor stops being readable.
            buffered[i] = true;
            for _ in 0..64 {
                match source.next()? {
                    Next::Frame(data) if supported(data) => match write_frame(sink, data) {
                        Err(err)
                            if i == 0
                                && matches!(
                                    err.raw_os_error(),
                                    Some(
                                        libc::ENOTCONN
                                            | libc::ECONNRESET
                                            | libc::EDESTADDRREQ
                                            | libc::EPIPE
                                    )
                                ) =>
                        {
                            return Ok(());
                        }
                        result => result?,
                    },
                    Next::Frame(_) | Next::Skipped => {}
                    Next::Closed => return Ok(()),
                    Next::Drained => {
                        buffered[i] = false;
                        break;
                    }
                }
            }
        }
    }
}

pub(super) fn address_monitor() -> Result<OwnedFd> {
    Ok(socket(
        AddressFamily::Route,
        SockType::Raw,
        SockFlag::empty(),
        None,
    )?)
}

/// An interface arriving reports RTM_IFINFO before it can send its first DHCP request.
pub(super) fn addresses_changed(message: &[u8]) -> bool {
    matches!(
        i32::from(message[3]),
        libc::RTM_NEWADDR | libc::RTM_DELADDR | libc::RTM_IFINFO
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };

    #[test]
    fn a_quiet_gateway_can_be_replaced_while_another_port_keeps_serving() {
        let open = |name: &str| {
            let (wire, link) = frame_pair().unwrap();
            wire.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let worker =
                start_relay(name.to_owned(), Frames::socket(link.into()).unwrap()).unwrap();
            (worker, wire)
        };
        let exchange = |worker: &UnixDatagram, wire: &UnixDatagram, marker: u8| {
            let mut frame = [marker; 42];
            frame[12..14].copy_from_slice(&[0x08, 0x06]);
            worker.send(&frame).unwrap();
            let mut received = [0; 42];
            assert_eq!(wire.recv(&mut received).unwrap(), frame.len());
            assert_eq!(received, frame);
        };
        let (old, old_wire) = open("en2");
        let (peer, peer_wire) = open("en3");
        exchange(&old, &old_wire, 1);
        // Leave the old relay sleeping in poll on a quiet link.
        thread::sleep(Duration::from_millis(20));
        let replacing = Instant::now();
        drop(old);
        let (new, new_wire) = open("en2");
        exchange(&new, &new_wire, 2);
        assert!(
            replacing.elapsed() < Duration::from_millis(750),
            "replacement waited for the old relay's one-second poll"
        );
        exchange(&peer, &peer_wire, 3);

        let limit = Instant::now() + Duration::from_secs(2);
        while old_wire.peer_addr().is_ok() {
            assert!(Instant::now() < limit, "old relay still running");
            thread::sleep(Duration::from_millis(10));
        }
        exchange(&new, &new_wire, 4);
        exchange(&peer, &peer_wire, 5);
    }

    #[test]
    fn a_full_frame_queue_drops_traffic_and_recovers_after_a_read() {
        let (writer, reader) = frame_pair().unwrap();
        for socket in [&writer, &reader] {
            assert_ne!(
                fcntl(socket, FcntlArg::F_GETFD).unwrap() & libc::FD_CLOEXEC,
                0
            );
        }
        writer.set_nonblocking(true).unwrap();
        let data = [0; MAX_FRAME];
        // Fill the receive queue directly so the next relay write must drop.
        loop {
            match writer.send(&data) {
                Ok(_) => continue,
                Err(err) if matches!(err.raw_os_error(), Some(libc::ENOBUFS | libc::EAGAIN)) => {
                    break;
                }
                Err(err) => panic!("{err}"),
            }
        }
        write_frame(writer.as_fd(), &data).unwrap();
        let mut buffer = [0; MAX_FRAME];
        assert_eq!(reader.recv(&mut buffer).unwrap(), MAX_FRAME);
        assert_eq!(writer.send(&data).unwrap(), MAX_FRAME);
    }

    #[test]
    fn frame_relay_filters_both_directions_and_releases_disconnected_workers() {
        let (wire, link) = frame_pair().unwrap();
        let (worker, local) = frame_pair().unwrap();
        let timeout = Duration::from_secs(2);
        wire.set_read_timeout(Some(timeout)).unwrap();
        worker.set_read_timeout(Some(timeout)).unwrap();
        let (exited, status) = mpsc::channel();
        thread::spawn(move || {
            let result = relay(
                Frames::socket(link.into()).unwrap(),
                Frames::socket(local.into()).unwrap(),
            );
            exited.send(result).unwrap();
        });

        let mut arp = vec![0; 42];
        arp[12..14].copy_from_slice(&[0x08, 0x06]);
        let mut ip = vec![0; 1514];
        ip[12..14].copy_from_slice(&[0x08, 0x00]);
        let mut buffer = [0; 1515];
        wire.send(&arp[..20]).unwrap();
        wire.send(&arp).unwrap();
        let n = worker.recv(&mut buffer).unwrap();
        assert_eq!(buffer[..n], arp);

        let mut oversized = ip.clone();
        oversized.push(0);
        assert_eq!(
            worker.send(&oversized).unwrap_err().raw_os_error(),
            Some(libc::EMSGSIZE)
        );
        setsockopt(&worker, sockopt::SndBuf, &4096).unwrap();
        worker.send(&oversized).unwrap();
        let mut tagged = ip.clone();
        tagged[12..18].copy_from_slice(&[0x81, 0x00, 0, 1, 0x08, 0x00]);
        worker.send(&tagged).unwrap();
        worker.send(&ip).unwrap();
        let n = wire.recv(&mut buffer).unwrap();
        assert_eq!(buffer[..n], ip);
        drop(worker);
        status.recv_timeout(timeout).unwrap().unwrap();
    }
}
