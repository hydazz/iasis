//! Supervise one gateway for each public NCM target on an attended hub.

use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read},
    net::Ipv4Addr,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
use super::linux::{Resolver, follow_network};
#[cfg(target_os = "macos")]
use super::macos::{Resolver, follow_network};
use anyhow::{Context, Result, bail, ensure};
use iasis_api::SharingPort as PortState;
use iasis_protocol::Port;

use super::Sharing;
use crate::{
    host::{Link, Medium},
    logging::hub_port,
    topology,
    watch::Watch,
};

const CHILD_HEALTH: Duration = Duration::from_secs(1);
/// Periodic rescans cover network changes the OS did not announce.
const REFRESH: Duration = Duration::from_secs(30);
const RETRY: Duration = Duration::from_secs(5);

type Target = (u64, Port, Medium);

struct Inputs {
    network_version: u64,
    targets: Vec<Target>,
    read: Instant,
    network: Network,
    interfaces: BTreeMap<u64, String>,
    #[cfg(target_os = "linux")]
    configurations: BTreeMap<u64, u8>,
}

impl Inputs {
    fn read(resolver: &mut Resolver, network_version: u64, targets: Vec<Target>) -> Result<Self> {
        let network = Network::read(resolver)?;
        #[cfg(target_os = "macos")]
        super::macos::check_helper()?;
        Ok(Self {
            network_version,
            targets,
            read: Instant::now(),
            network,
            interfaces: topology::ncm_interfaces()?,
            #[cfg(target_os = "linux")]
            configurations: super::linux::usb_configurations()?,
        })
    }
}

struct Network {
    dns: Ipv4Addr,
    subnets: Vec<(u32, u32)>,
}

impl Network {
    fn read(resolver: &mut Resolver) -> Result<Self> {
        let mut local = Vec::new();
        for interface in nix::ifaddrs::getifaddrs()? {
            let ipv4 = |addr: Option<nix::sys::socket::SockaddrStorage>| {
                addr?.as_sockaddr_in().map(|s| s.ip())
            };
            if let (Some(addr), Some(mask)) = (ipv4(interface.address), ipv4(interface.netmask)) {
                local.push((addr, u32::from(mask)));
            }
        }

        let dns = resolver.server(|ip| {
            let first = ip.octets()[0];
            first != 0
                && first < 224
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !local.iter().any(|(addr, _)| addr == ip)
        })?;
        let subnets = local
            .into_iter()
            .filter(|(_, mask)| *mask != 0)
            .map(|(addr, mask)| (u32::from(addr) & mask, mask))
            .collect();
        Ok(Self { dns, subnets })
    }

    fn subnet(&self, port: u8) -> Result<Ipv4Addr> {
        // Each gateway has its own Ethernet segment. Avoid masking the host LAN
        // (including an internal MDM or DNS server) on the client.
        let subnet = [
            Ipv4Addr::new(10, 197, port, 0),
            Ipv4Addr::new(172, 28, port, 0),
            Ipv4Addr::new(192, 168, 240 + port, 0),
        ];
        subnet
            .into_iter()
            .find(|candidate| {
                candidate.octets()[..3] != self.dns.octets()[..3]
                    && self.subnets.iter().all(|(network, mask)| {
                        let common = *mask & 0xffffff00;
                        u32::from(*candidate) & common != *network & common
                    })
            })
            .context("No USB subnet available without overlapping the host's networks")
    }
}

#[derive(Debug, PartialEq)]
enum Gateway {
    Serve {
        interface: String,
        device_id: u64,
        dns: Ipv4Addr,
        subnet: Ipv4Addr,
    },
    #[cfg(target_os = "linux")]
    Prepare {
        device_id: u64,
        configuration: Option<u8>,
    },
    #[cfg(target_os = "linux")]
    Tunnel {
        session: Arc<crate::tunnel::Session>,
        dns: Ipv4Addr,
        subnet: Ipv4Addr,
    },
}

struct Worker {
    child: Child,
    phase: Phase,
    started: Instant,
}

enum Phase {
    Starting(mpsc::Receiver<()>),
    Serving,
    #[cfg(target_os = "linux")]
    Preparing(std::process::ChildStdout),
}

enum Progress {
    Starting,
    Active,
    #[cfg(target_os = "linux")]
    Prepared,
    #[cfg(target_os = "linux")]
    Waiting(Option<String>),
}

impl Worker {
    fn start(gateway: &Gateway, changes: &Arc<Watch>) -> Result<Self> {
        let executable = std::env::current_exe()?.with_file_name("iasis-gateway");
        let mut cmd = Command::new(&executable);
        let frames = match gateway {
            Gateway::Serve {
                interface,
                device_id,
                dns,
                subnet,
            } => {
                cmd.arg(interface)
                    .arg(subnet.to_string())
                    .arg(device_id.to_string())
                    .arg(dns.to_string());
                #[cfg(target_os = "macos")]
                {
                    Some(super::macos::open_frames(*device_id)?)
                }
                #[cfg(target_os = "linux")]
                {
                    None
                }
            }
            #[cfg(target_os = "linux")]
            Gateway::Prepare { device_id, .. } => {
                cmd.arg("prepare").arg(device_id.to_string());
                None
            }
            #[cfg(target_os = "linux")]
            Gateway::Tunnel {
                session,
                dns,
                subnet,
            } => {
                cmd.arg("tunnel")
                    .arg(subnet.to_string())
                    .arg(dns.to_string());
                Some(session.attach()?)
            }
        };
        if let Some(socket) = &frames {
            use std::os::{fd::AsRawFd, unix::process::CommandExt};
            let fd = socket.as_raw_fd();
            // The child inherits its frame socket on fd 3. Only async-signal-safe
            // syscalls may run between fork and exec.
            unsafe {
                cmd.pre_exec(move || {
                    let result = if fd == 3 {
                        nix::libc::fcntl(3, nix::libc::F_SETFD, 0)
                    } else {
                        nix::libc::dup2(fd, 3)
                    };
                    if result == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("starting {}", executable.display()))?;
        drop(frames);
        let stdout = child.stdout.take().unwrap();
        let phase = match gateway {
            #[cfg(target_os = "linux")]
            Gateway::Prepare { .. } => Phase::Preparing(stdout),
            _ => {
                let (tx, rx) = mpsc::channel();
                let changes = changes.clone();
                thread::spawn(move || {
                    let mut line = String::new();
                    if BufReader::new(stdout).read_line(&mut line).is_ok()
                        && line.trim_end() == "READY"
                    {
                        let _ = tx.send(());
                        changes.changed();
                    }
                });
                Phase::Starting(rx)
            }
        };
        Ok(Self {
            child,
            phase,
            started: Instant::now(),
        })
    }

    fn poll(&mut self) -> Result<Progress> {
        if let Some(status) = self.child.try_wait()? {
            #[cfg(target_os = "linux")]
            if status.success()
                && let Phase::Preparing(stdout) = &mut self.phase
            {
                let mut result = String::new();
                stdout.take(1024).read_to_string(&mut result)?;
                return match result.trim_end() {
                    "" => Ok(Progress::Prepared),
                    "UNSUPPORTED" => Ok(Progress::Waiting(None)),
                    message if let Some(problem) = message.strip_prefix("BLOCKED ") => {
                        Ok(Progress::Waiting(Some(problem.to_owned())))
                    }
                    other => bail!("unexpected USB preparation result {other:?}"),
                };
            }
            let mut error = String::new();
            self.child
                .stderr
                .take()
                .unwrap()
                .take(8192)
                .read_to_string(&mut error)?;
            ensure!(error.trim().is_empty(), "{}", error.trim());
            bail!("USB gateway ended ({status})");
        }
        if let Phase::Starting(rx) = &self.phase
            && rx.try_recv().is_ok()
        {
            self.phase = Phase::Serving;
        }
        if matches!(self.phase, Phase::Serving) {
            return Ok(Progress::Active);
        }
        ensure!(
            self.started.elapsed() < Duration::from_secs(5),
            "USB gateway did not become ready"
        );
        Ok(Progress::Starting)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.child.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

enum Service {
    /// Keep the last failure visible while a gateway is retrying.
    Running {
        worker: Worker,
        problem: Option<String>,
    },
    Retry {
        at: Instant,
        problem: Option<String>,
    },
    #[cfg(target_os = "linux")]
    Waiting(Option<String>),
}

impl Service {
    fn start(gateway: &Gateway, changes: &Arc<Watch>, problem: Option<String>) -> Result<Self> {
        match Worker::start(gateway, changes) {
            Ok(worker) => Ok(Self::Running { worker, problem }),
            #[cfg(target_os = "macos")]
            Err(e) if e.is::<super::macos::HelperUnavailable>() => Err(e),
            Err(e) => Ok(Self::retry(Some(format!("{e:#}")))),
        }
    }

    fn retry(problem: Option<String>) -> Self {
        Self::Retry {
            at: Instant::now() + RETRY,
            problem,
        }
    }
}

pub(super) struct PortGateway {
    /// Its hub and port, as the log names them.
    hub_port: String,
    gateway: Gateway,
    service: Service,
    logged: Option<(bool, bool, Option<String>)>,
}

impl Drop for PortGateway {
    fn drop(&mut self) {
        log::info!("{}: internet sharing ended", self.hub_port);
    }
}

impl PortGateway {
    fn start(hub: u64, port: Port, gateway: Gateway, changes: &Arc<Watch>) -> Result<Self> {
        let service = Service::start(&gateway, changes, None)?;
        Ok(Self {
            hub_port: hub_port(hub, port),
            gateway,
            service,
            logged: None,
        })
    }

    /// Log what changed. A retry with the same problem changes nothing.
    fn log(&mut self, active: bool, problem: Option<&str>) {
        #[cfg(target_os = "linux")]
        let unsupported = matches!(self.service, Service::Waiting(None));
        #[cfg(not(target_os = "linux"))]
        let unsupported = false;
        let now = (active, unsupported, problem.map(str::to_owned));
        if self.logged.as_ref() == Some(&now) {
            return;
        }
        let port = &self.hub_port;
        match &now {
            (true, ..) => log::info!("{port}: internet sharing active"),
            (false, true, _) => log::info!(
                "{port}: internet sharing isn't supported on this device in its current mode"
            ),
            (false, false, None) => log::info!("{port}: internet sharing starting"),
            (false, false, Some(problem)) => {
                log::warn!("{port}: internet sharing stopped: {problem}");
            }
        }
        self.logged = Some(now);
    }

    fn due(&self) -> Option<Instant> {
        match &self.service {
            Service::Running { .. } => Some(Instant::now() + CHILD_HEALTH),
            Service::Retry { at, .. } => Some(*at),
            #[cfg(target_os = "linux")]
            Service::Waiting(_) => None,
        }
    }

    fn status(&mut self, changes: &Arc<Watch>) -> Result<(bool, Option<String>)> {
        if let Service::Retry { at, problem } = &mut self.service
            && Instant::now() >= *at
        {
            let problem = problem.take();
            self.service = Service::start(&self.gateway, changes, problem)?;
        }
        if let Service::Running { worker, problem } = &mut self.service {
            self.service = match worker.poll() {
                Ok(Progress::Starting) => return Ok((false, problem.clone())),
                Ok(Progress::Active) => return Ok((true, None)),
                #[cfg(target_os = "linux")]
                Ok(Progress::Prepared) => Service::retry(None),
                #[cfg(target_os = "linux")]
                Ok(Progress::Waiting(problem)) => Service::Waiting(problem),
                Err(e) => Service::retry(Some(format!("{e:#}"))),
            };
        }
        Ok(match &self.service {
            Service::Retry { problem, .. } => (false, problem.clone()),
            #[cfg(target_os = "linux")]
            Service::Waiting(problem) => (false, problem.clone()),
            _ => (false, None),
        })
    }
}

type Gateways = BTreeMap<(u64, Port), PortGateway>;

fn reconcile(
    gateways: &mut Gateways,
    inputs: &Inputs,
    changes: &Arc<Watch>,
) -> Result<Vec<PortState>> {
    let mut desired = BTreeMap::new();
    for (serial, port, medium) in &inputs.targets {
        let (serial, port) = (*serial, *port);
        let gateway = match medium {
            #[cfg(target_os = "linux")]
            Medium::Tunnel(session) => Gateway::Tunnel {
                session: session.clone(),
                dns: inputs.network.dns,
                subnet: inputs.network.subnet(port.number())?,
            },
            &Medium::Usb(device_id) => match inputs.interfaces.get(&device_id) {
                Some(interface) => Gateway::Serve {
                    interface: interface.clone(),
                    device_id,
                    dns: inputs.network.dns,
                    subnet: inputs.network.subnet(port.number())?,
                },
                #[cfg(target_os = "linux")]
                None => Gateway::Prepare {
                    device_id,
                    configuration: inputs.configurations.get(&device_id).copied(),
                },
                #[cfg(target_os = "macos")]
                None => continue,
            },
        };
        desired.insert((serial, port), gateway);
    }
    // Release old captures before a reused interface name starts serving a new attachment.
    gateways.retain(|key, value| desired.get(key) == Some(&value.gateway));
    let mut ports = Vec::with_capacity(desired.len());
    for ((serial, port), gateway) in desired {
        use std::collections::btree_map::Entry;
        let entry = match gateways.entry((serial, port)) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                entry.insert(PortGateway::start(serial, port, gateway, changes)?)
            }
        };
        let (active, problem) = entry.status(changes)?;
        entry.log(active, problem.as_deref());
        ports.push(PortState {
            hub: format!("{serial:016x}"),
            port: port.number(),
            active,
            problem,
        });
    }
    Ok(ports)
}

impl Sharing {
    /// Reconcile gateways with the current port and network state. With sharing disabled,
    /// sleep until the preference changes.
    pub fn run(&self, attended: impl Fn() -> Vec<(u64, Arc<Link>)>) {
        let mut resolver = Resolver::new();
        let network_version = Arc::new(AtomicU64::new(0));
        let announce = {
            let (version, changes) = (network_version.clone(), self.changes.clone());
            move || {
                version.fetch_add(1, Ordering::Relaxed);
                changes.changed();
            }
        };
        if let Err(error) = follow_network(announce) {
            log::warn!("Host networks are read every {REFRESH:?}: {error:#}");
        }
        let mut inputs: Option<Inputs> = None;
        let mut gateways = Gateways::new();
        let mut retry = None;
        loop {
            let seen = self.changes.count();
            let hubs = attended();
            let enabled = self.state.lock().unwrap().enabled;
            let mut due = None;
            let result = if !enabled || hubs.is_empty() {
                inputs = None;
                retry = None;
                gateways.clear();
                Ok(None)
            } else if retry.is_some_and(|at| at > Instant::now()) {
                // Hub status and port changes can't make a failed host check succeed.
                self.changes.wait(seen, retry);
                continue;
            } else {
                retry = None;
                let targets = hubs
                    .iter()
                    .flat_map(|(serial, link)| {
                        link.sharing_targets()
                            .into_iter()
                            .map(|(port, device)| (*serial, port, device))
                    })
                    .collect::<Vec<_>>();
                (|| {
                    let version = network_version.load(Ordering::Relaxed);
                    let current = inputs.take().filter(|inputs| {
                        inputs.network_version == version
                            && inputs.targets == targets
                            && inputs.read.elapsed() < REFRESH
                    });
                    let current = match current {
                        Some(current) => current,
                        None => Inputs::read(&mut resolver, version, targets)?,
                    };
                    let current = inputs.insert(current);
                    due = Some(current.read + REFRESH);
                    reconcile(&mut gateways, current, &self.changes).map(Some)
                })()
            };
            if result.is_err() {
                inputs = None;
                gateways.clear();
                retry = Some(Instant::now() + RETRY);
                due = retry;
            }
            for at in gateways.values().filter_map(PortGateway::due) {
                due = Some(due.map_or(at, |due| due.min(at)));
            }
            let Some(sharing) = self.publish(enabled, result) else {
                continue;
            };
            for (_, link) in &hubs {
                link.set_internet_sharing(sharing);
            }
            self.changes.wait(seen, due);
        }
    }

    /// Publish a pass made with sharing `enabled` and return whether the hubs may advertise
    /// sharing. None if `configure` changed the preference during the pass. It has already
    /// cleared the ports and woken the supervisor for another pass.
    fn publish(&self, enabled: bool, result: Result<Option<Vec<PortState>>>) -> Option<bool> {
        let mut state = self.state.lock().unwrap();
        if state.enabled != enabled {
            return None;
        }
        let before = state.clone();
        (state.ready, state.problem, state.ports) = match result {
            Ok(Some(ports)) => (true, None, ports),
            Ok(None) => (false, None, Vec::new()),
            Err(error) => {
                let problem = format!("{error:#}");
                if before.problem.as_ref() != Some(&problem) {
                    log::warn!("Internet sharing stopped: {problem}");
                }
                (false, Some(problem), Vec::new())
            }
        };
        let sharing = state.ready;
        let moved = before != *state;
        drop(state);
        if moved {
            self.changes.changed();
        }
        Some(sharing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_subnet_does_not_hide_a_host_lan_or_a_more_specific_route() {
        let mut network = Network {
            dns: Ipv4Addr::new(10, 0, 0, 1),
            subnets: vec![(0x0a000000, 0xff000000)],
        };
        assert_eq!(network.subnet(2).unwrap(), Ipv4Addr::new(172, 28, 2, 0));
        network.subnets.push((0xac1c0280, 0xffffff80));
        assert_eq!(network.subnet(2).unwrap(), Ipv4Addr::new(192, 168, 242, 0));
        network.subnets.push((0xc0a80000, 0xffff0000));
        assert!(network.subnet(2).is_err());
    }

    #[test]
    fn usb_subnet_leaves_the_advertised_resolver_reachable() {
        let network = Network {
            dns: Ipv4Addr::new(10, 197, 2, 53),
            subnets: vec![],
        };
        assert_eq!(network.subnet(2).unwrap(), Ipv4Addr::new(172, 28, 2, 0));
    }

    #[test]
    fn the_indicator_tracks_readiness_even_without_a_device() {
        let dir = tempfile::tempdir().unwrap();
        let sharing = Sharing::open(dir.path().join("sharing.json"), Arc::default());
        sharing.configure(true).unwrap();
        assert!(!sharing.state().unwrap().ready);
        assert_eq!(sharing.publish(true, Ok(Some(vec![]))), Some(true));
        assert!(sharing.state().unwrap().ready);

        let error = anyhow::anyhow!("Helper unavailable");
        assert_eq!(sharing.publish(true, Err(error)), Some(false));
        let state = sharing.state().unwrap();
        assert!(state.enabled && !state.ready);
        assert_eq!(state.problem.as_deref(), Some("Helper unavailable"));
        assert!(state.ports.is_empty());

        assert_eq!(sharing.publish(true, Ok(Some(vec![]))), Some(true));
        assert!(sharing.state().unwrap().problem.is_none());
        sharing.configure(false).unwrap();
        assert!(!sharing.state().unwrap().ready);
    }

    #[test]
    fn turning_sharing_off_during_a_pass_discards_the_pass() {
        let dir = tempfile::tempdir().unwrap();
        let sharing = Sharing::open(dir.path().join("sharing.json"), Arc::default());
        sharing.configure(true).unwrap();
        let enabled = sharing.state().unwrap().enabled;
        sharing.configure(false).unwrap();
        let port = PortState {
            hub: "0000000000000001".into(),
            port: 1,
            active: true,
            problem: None,
        };
        assert_eq!(sharing.publish(enabled, Ok(Some(vec![port]))), None);
        let state = sharing.state().unwrap();
        assert!(!state.enabled && state.ports.is_empty());
        assert_eq!(sharing.publish(false, Ok(None)), Some(false));
    }

    #[test]
    fn sharing_preference_survives_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sharing.json");
        let enabled = |sharing: &Sharing| sharing.state().unwrap().enabled;
        let sharing = Sharing::open(path.clone(), Arc::default());
        assert!(!enabled(&sharing));
        sharing.configure(true).unwrap();
        let restored = Sharing::open(path.clone(), Arc::default());
        assert!(enabled(&restored));
        restored.configure(false).unwrap();
        assert!(!enabled(&Sharing::open(path, Arc::default())));
    }
}
