use std::os::fd::{AsRawFd, OwnedFd};

use anyhow::{Context, Result, ensure};
use nix::{
    libc,
    sys::{
        socket::{
            AddressFamily, NetlinkAddr, SockFlag, SockProtocol, SockType, bind, setsockopt, socket,
            sockopt,
        },
        time::{TimeVal, TimeValLike},
    },
};
pub(super) const CAPTURE_PERMISSION: &str =
    "USB packet capture requires CAP_NET_RAW on iasis-gateway.";

pub(super) fn open_link(link: &str, target: u64) -> Result<(pcap::Capture<pcap::Active>, OwnedFd)> {
    // Protocol zero keeps this socket transmit-only. Open it before changing
    // IFF_UP so a caller without packet access leaves the interface alone.
    let tx = socket(
        AddressFamily::Packet,
        SockType::Raw,
        SockFlag::SOCK_CLOEXEC,
        None,
    )
    .map_err(|err| match err {
        nix::errno::Errno::EPERM | nix::errno::Errno::EACCES => anyhow::anyhow!(CAPTURE_PERMISSION),
        _ => anyhow::Error::new(err).context("open USB packet transmitter"),
    })?;
    let (index, flags) = nix::ifaddrs::getifaddrs()?
        .filter(|iface| iface.interface_name == link)
        .find_map(|iface| Some((iface.address?.as_link_addr()?.ifindex(), iface.flags)))
        .context("USB network interface disappeared")?;
    let index = i32::try_from(index)?;
    super::verify_attachment(link, target)?;
    if !flags.contains(nix::net::if_::InterfaceFlags::IFF_UP) {
        bring_up(index).with_context(|| format!("bring up {link} (requires CAP_NET_ADMIN)"))?;
    }
    let capture = super::capture(link)?;
    // AF_PACKET returns a variable-length sockaddr according to its hardware address.
    let mut address: libc::sockaddr_ll = unsafe { std::mem::zeroed() };
    let mut length = size_of_val(&address) as libc::socklen_t;
    nix::errno::Errno::result(unsafe {
        libc::getsockname(capture.as_raw_fd(), (&raw mut address).cast(), &mut length)
    })?;
    ensure!(
        address.sll_family == libc::AF_PACKET as u16 && address.sll_ifindex == index,
        "USB capture changed its interface"
    );
    address.sll_protocol = 0;
    nix::errno::Errno::result(unsafe {
        libc::bind(
            tx.as_raw_fd(),
            (&raw const address).cast(),
            size_of_val(&address) as libc::socklen_t,
        )
    })
    .context("bind USB packet transmitter")?;
    setsockopt(&tx, sockopt::SendTimeout, &TimeVal::milliseconds(250))?;
    Ok((capture, tx))
}

pub(super) fn addresses_changed(_message: &[u8]) -> bool {
    // This socket subscribes only to link and IPv4 address changes.
    true
}

/// An interface arriving reports RTM_NEWLINK before it can send its first DHCP request.
pub(super) fn address_monitor() -> Result<OwnedFd> {
    let fd = socket(
        AddressFamily::Netlink,
        SockType::Raw,
        SockFlag::SOCK_CLOEXEC,
        SockProtocol::NetlinkRoute,
    )?;
    bind(
        fd.as_raw_fd(),
        &NetlinkAddr::new(0, (libc::RTMGRP_LINK | libc::RTMGRP_IPV4_IFADDR) as u32),
    )?;
    Ok(fd)
}

fn bring_up(index: i32) -> Result<()> {
    use nix::sys::socket::{MsgFlags, recv, sendto};

    // RTM_NEWLINK changes only IFF_UP and addresses the verified ifindex.
    // The interface name can already belong to another attachment after an unplug.
    #[repr(C)]
    struct LinkRequest {
        header: libc::nlmsghdr,
        interface: libc::ifinfomsg,
    }
    let fd = socket(
        AddressFamily::Netlink,
        SockType::Raw,
        SockFlag::SOCK_CLOEXEC,
        SockProtocol::NetlinkRoute,
    )?;
    let mut request: LinkRequest = unsafe { std::mem::zeroed() };
    request.header.nlmsg_len = size_of_val(&request) as u32;
    request.header.nlmsg_type = libc::RTM_NEWLINK;
    request.header.nlmsg_flags = (libc::NLM_F_REQUEST | libc::NLM_F_ACK) as u16;
    request.interface.ifi_index = index;
    request.interface.ifi_flags = libc::IFF_UP as u32;
    request.interface.ifi_change = libc::IFF_UP as u32;
    let bytes =
        unsafe { std::slice::from_raw_parts((&raw const request).cast(), size_of_val(&request)) };
    sendto(
        fd.as_raw_fd(),
        bytes,
        &NetlinkAddr::new(0, 0),
        MsgFlags::empty(),
    )?;
    let mut reply = [0u8; size_of::<libc::nlmsghdr>() + size_of::<libc::nlmsgerr>()];
    let n = recv(fd.as_raw_fd(), &mut reply, MsgFlags::empty())?;
    // The kernel acknowledges RTM_NEWLINK with NLMSG_ERROR and a zero or negative errno.
    let header_len = size_of::<libc::nlmsghdr>();
    ensure!(
        n >= header_len + 4 && u16::from_ne_bytes([reply[4], reply[5]]) == libc::NLMSG_ERROR as u16,
        "invalid kernel reply to interface change"
    );
    let code = i32::from_ne_bytes(reply[header_len..header_len + 4].try_into().unwrap());
    if code != 0 {
        return Err(std::io::Error::from_raw_os_error(-code).into());
    }
    Ok(())
}
