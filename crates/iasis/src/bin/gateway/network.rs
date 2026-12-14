use std::{
    collections::{HashMap, HashSet},
    io,
    net::Ipv4Addr,
    sync::Arc,
    time::Duration,
};

use pktkit::{
    EtherType, Frame, IpPrefix, L2Adapter, L2AdapterConfig, L2Device, L2Handler, L3Device, MacAddr,
    Packet,
    dhcp::{Server, ServerConfig},
    slirp::Stack,
};

/// Limit renewal wakes on sleeping Macs while bounding how long stale routes survive a
/// change of network or the end of sharing.
const LEASE: Duration = Duration::from_secs(20 * 60);

pub(super) fn unicast(ip: Ipv4Addr) -> bool {
    let first = ip.octets()[0];
    first != 0 && first < 224 && !ip.is_loopback() && !ip.is_link_local()
}

/// This computer's own addresses. A gateway never serves them: a computer wired
/// to its own hub would otherwise lease an address and route through itself.
#[derive(Default)]
pub(super) struct Local {
    pub(super) macs: HashSet<MacAddr>,
    pub(super) ips: HashSet<Ipv4Addr>,
}

pub(super) struct Gateway {
    /// Started for the first peer, which keeps the client address across sleep.
    dhcp: Option<Server>,
    dns: Ipv4Addr,
    output: L2Handler,
    router: Arc<L2Adapter>,
    gateway: Ipv4Addr,
    client: Ipv4Addr,
    peer: Option<MacAddr>,
}

impl Gateway {
    pub(super) fn new(network: Ipv4Addr, dns: Ipv4Addr, output: L2Handler) -> io::Result<Self> {
        let [a, b, c, _] = network.octets();
        let gateway = Ipv4Addr::new(a, b, c, 2);
        let client = Ipv4Addr::new(a, b, c, 15);
        let mac = MacAddr::new([0x52, 0x55, a, b, c, 2]);
        let stack = Stack::new();
        stack.set_addr(IpPrefix::new(gateway.into(), 24))?;
        let router = L2Adapter::new_arc(stack, L2AdapterConfig::default().mac(mac));
        router.set_handler(output.clone());
        Ok(Self {
            dhcp: None,
            dns,
            output,
            router,
            gateway,
            client,
            peer: None,
        })
    }

    fn forward(&self, packet: &Packet, dst: Ipv4Addr, local: &Local) -> bool {
        packet.ipv4_src_addr() == Some(self.client)
            && unicast(dst)
            && !local.ips.contains(&dst)
            && dst.octets()[..3] != self.gateway.octets()[..3]
    }

    pub(super) fn receive(&mut self, frame: &Frame, local: &Local) -> io::Result<()> {
        let Some(from) = frame.src_mac() else {
            return Ok(());
        };
        if !from.is_unicast()
            || from == MacAddr::zero()
            || local.macs.contains(&from)
            || from == self.router.hw_addr()
            || self.peer.is_some_and(|peer| peer != from)
        {
            return Ok(());
        }

        let device: &dyn L2Device = match frame.ether_type() {
            EtherType::ARP if frame.payload().get(8..14) == Some(from.as_slice()) => &*self.router,
            EtherType::IPV4 => {
                let ip = Packet::from_slice(frame.payload());
                if ip.version() != 4 || !ip.is_valid() {
                    return Ok(());
                }
                let Some(dst) = ip.ipv4_dst_addr() else {
                    return Ok(());
                };
                if (dst == Ipv4Addr::BROADCAST || dst == self.gateway)
                    && !ip.ipv4_is_fragment()
                    && ip
                        .udp()
                        .is_some_and(|udp| udp.src_port() == 68 && udp.dst_port() == 67)
                {
                    // A Mac back from sleep asks for its address again. A server with no
                    // record of it would grant only a minute unless it is reserved.
                    &*self.dhcp.get_or_insert_with(|| {
                        let server = Server::new(
                            ServerConfig::new(self.gateway, self.client, self.client)
                                .router(self.gateway)
                                .dns(vec![self.dns])
                                .mac(self.router.hw_addr())
                                .lease_time(LEASE)
                                .static_leases(HashMap::from([(from, self.client)])),
                        );
                        server.set_handler(self.output.clone());
                        server
                    })
                } else if self.forward(ip, dst, local) {
                    &*self.router
                } else {
                    return Ok(());
                }
            }
            _ => return Ok(()),
        };
        self.peer = Some(from);
        device.send(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pktkit::{
        Protocol,
        build::{build_ipv4, build_udp},
        build_frame,
    };
    use std::sync::Mutex;

    const NETWORK: Ipv4Addr = Ipv4Addr::new(10, 197, 1, 0);
    const DNS: Ipv4Addr = Ipv4Addr::new(192, 168, 8, 1);
    const HOST: MacAddr = MacAddr([2, 0, 0, 0, 0, 1]);
    /// This computer's USB device interface when it is wired to one of its own hub's ports.
    const OWN_DEVICE: MacAddr = MacAddr([2, 0, 0, 0, 0, 4]);
    const PEER: MacAddr = MacAddr([2, 0, 0, 0, 0, 2]);

    fn discover(from: MacAddr) -> Vec<u8> {
        client_message(from, &[53, 1, 1])
    }

    fn client_message(from: MacAddr, options: &[u8]) -> Vec<u8> {
        let src = Ipv4Addr::UNSPECIFIED;
        let dst = Ipv4Addr::BROADCAST;
        let mut bootp = vec![0; 240];
        bootp[0..3].copy_from_slice(&[1, 1, 6]);
        bootp[4..8].copy_from_slice(&1u32.to_be_bytes());
        bootp[28..34].copy_from_slice(from.as_slice());
        bootp[236..240].copy_from_slice(&[99, 130, 83, 99]);
        bootp.extend_from_slice(options);
        bootp.push(255);
        let udp = build_udp(src.into(), dst.into(), 68, 67, &bootp);
        build_frame(
            MacAddr::broadcast(),
            from,
            EtherType::IPV4,
            &build_ipv4(src, dst, Protocol::UDP, 64, &udp),
        )
    }

    /// The lease options of the gateway's one reply.
    fn reply_options(captured: &Mutex<Vec<Vec<u8>>>) -> std::collections::BTreeMap<u8, Vec<u8>> {
        let replies = captured.lock().unwrap();
        assert_eq!(replies.len(), 1);
        let frame = Frame::from_slice(&replies[0]);
        let ip = Packet::from_slice(frame.payload());
        let payload = ip.udp().unwrap().payload();
        let mut remaining = &payload[240..];
        let mut options = std::collections::BTreeMap::new();
        while remaining[0] != 255 {
            let len = remaining[1] as usize;
            options.insert(remaining[0], remaining[2..2 + len].to_vec());
            remaining = &remaining[2 + len..];
        }
        options
    }

    #[test]
    fn dhcp_serves_one_usb_peer_with_host_dns() {
        let captured = Arc::new(Mutex::new(Vec::new()));
        let output = captured.clone();
        let mut gateway = Gateway::new(
            NETWORK,
            DNS,
            Arc::new(move |f| {
                output.lock().unwrap().push(f.as_bytes().to_vec());
                Ok(())
            }),
        )
        .unwrap();
        let local = Local {
            macs: HashSet::from([HOST, OWN_DEVICE]),
            ips: HashSet::new(),
        };
        for from in [HOST, OWN_DEVICE, PEER, MacAddr([2, 0, 0, 0, 0, 3])] {
            gateway
                .receive(Frame::from_slice(&discover(from)), &local)
                .unwrap();
        }
        let replies = captured.lock().unwrap();
        assert_eq!(replies.len(), 1);
        let frame = Frame::from_slice(&replies[0]);
        assert_eq!(frame.src_mac(), Some(gateway.router.hw_addr()));
        let ip = Packet::from_slice(frame.payload());
        let payload = ip.udp().unwrap().payload();
        assert_eq!(&payload[16..20], &gateway.client.octets());
        assert_eq!(&payload[28..34], PEER.as_slice());
        drop(replies);
        let options = reply_options(&captured);
        assert_eq!(options[&53], [2]); // OFFER
        assert_eq!(options[&3], gateway.gateway.octets());
        assert_eq!(options[&6], DNS.octets());
        assert_eq!(options[&51], (LEASE.as_secs() as u32).to_be_bytes());
    }

    /// A Mac that slept through a gateway restart asks for its old address without an offer.
    /// A minute's lease would wake it again a minute into its next sleep.
    #[test]
    fn a_peer_back_from_sleep_keeps_the_full_lease() {
        let captured = Arc::new(Mutex::new(Vec::new()));
        let output = captured.clone();
        let mut gateway = Gateway::new(
            NETWORK,
            DNS,
            Arc::new(move |f| {
                output.lock().unwrap().push(f.as_bytes().to_vec());
                Ok(())
            }),
        )
        .unwrap();
        let mut request = vec![53, 1, 3, 50, 4];
        request.extend_from_slice(&gateway.client.octets());
        gateway
            .receive(
                Frame::from_slice(&client_message(PEER, &request)),
                &Local::default(),
            )
            .unwrap();
        let options = reply_options(&captured);
        assert_eq!(options[&53], [5]); // ACK
        assert_eq!(options[&51], (LEASE.as_secs() as u32).to_be_bytes());
    }

    #[test]
    fn permits_lan_dns_and_mdm_while_isolating_host_and_client_addresses() {
        let gateway = Gateway::new(NETWORK, DNS, Arc::new(|_| Ok(()))).unwrap();
        let host_ip = Ipv4Addr::new(192, 168, 8, 20);
        let broadcast = Ipv4Addr::new(192, 168, 8, 255);
        let local = Local {
            macs: HashSet::new(),
            ips: HashSet::from([host_ip, broadcast]),
        };
        let forward = |src, dst| {
            let ip = build_ipv4(src, dst, Protocol::TCP, 64, &[]);
            gateway.forward(Packet::from_slice(&ip), dst, &local)
        };
        assert!(forward(gateway.client, DNS));
        assert!(forward(gateway.client, Ipv4Addr::new(192, 168, 8, 80)));
        for dst in [
            host_ip,
            broadcast,
            Ipv4Addr::LOCALHOST,
            Ipv4Addr::new(169, 254, 2, 1),
            gateway.gateway,
            gateway.client,
        ] {
            assert!(!forward(gateway.client, dst));
        }
        assert!(!forward(Ipv4Addr::new(10, 197, 2, 15), DNS));
    }
}
