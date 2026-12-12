use std::{
    collections::HashMap,
    fs::File,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use chrono::{Local, Utc};
use clap::{Args, Parser, Subcommand, ValueEnum};
use iasis::{
    agent::Client,
    home::Home,
    identity::{self, AppleMode},
    parse_port, parse_serial, progress, update, view,
};
use iasis_api::{
    AppleUsb, Companion, Diagnostics, Hint, HubView, Job, JobRecord, Operation, OperationStep,
    PortPower, PortView, PowerSource, Reply, Request, RestoreOptions, Selection, SetupChoices,
    State, StepKind, StepState, Supply, Target, Usb, UsbDevice, UsbLink,
};
use iasis_protocol::{DebugActions, Link, Port, PortAction, RestorePhase, Status};

#[derive(Parser)]
#[command(
    version,
    about = "Control Iasis hubs and restore devices. Run without a command to list hubs and ports.",
    long_about = "Control Iasis hubs and restore devices. Run without a command to list hubs and ports.\n\nWhen several hubs are connected, use --hub NAME or --serial SERIAL to select one."
)]
struct Cli {
    /// Select a hub by its 16-digit hexadecimal serial
    #[arg(long, global = true, value_parser = parse_serial)]
    serial: Option<u64>,
    /// Select a hub by name (case-insensitive)
    #[arg(long, global = true, conflicts_with = "serial")]
    hub: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Watch connected hubs and their ports
    Watch,
    /// Identify devices by port and confirm their ECIDs for restore
    Restore(Restore),
    /// Inspect active and recent jobs, including jobs submitted by another client
    Jobs {
        /// Job IDs (default: all jobs)
        #[arg(value_delimiter = ',')]
        ids: Vec<u64>,
        /// Follow selected jobs to completion, or watch all jobs when no IDs are given
        #[arg(long)]
        watch: bool,
    },
    /// Revive the devices on the selected ports
    Revive(Revive),
    /// Advance Setup Assistant on the selected iPhones and iPads. Options override the restore
    /// settings for this request only
    AdvanceSetup {
        /// Port numbers, separated by commas
        #[arg(long, value_delimiter = ',', value_parser = parse_port, required = true)]
        ports: Vec<Port>,
        #[command(flatten)]
        setup: SetupFlags,
    },
    /// List, download or import IPSW images
    Images {
        #[command(subcommand)]
        command: Option<ImagesCommand>,
    },
    /// Show which ports are sharing this host's internet connection
    Sharing {
        #[arg(long)]
        json: bool,
    },
    /// Show this host's settings, or change the ones named
    Settings {
        /// Share this host's internet connection with attached USB devices
        #[arg(long, value_enum)]
        sharing: Option<Switch>,
        #[command(flatten)]
        restore: RestoreFlags,
        #[arg(long)]
        json: bool,
    },
    /// Manage this host's supervision identity for pairing with enrolled devices
    Supervision {
        #[command(subcommand)]
        command: Option<SupervisionCommand>,
    },
    /// List hubs and their IasisOS versions
    List,
    /// Show hub temperatures, power faults and USB diagnostics
    Status {
        #[arg(long)]
        json: bool,
        /// Refresh once a second
        #[arg(long)]
        watch: bool,
    },
    /// Install the bundled IasisOS or a UF2 file. The ports briefly lose power
    Update { file: Option<PathBuf> },
    /// Save recent host and hub events as a diagnostic report
    Report {
        /// Output path (default: a dated log in the current folder). Use - for stdout
        file: Option<PathBuf>,
    },
    /// Show USB devices and link speeds by port
    Ports {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        watch: bool,
    },
    /// Set the hub name. An empty name clears it
    Rename { name: String },
    /// Set the light brightness as a percentage (default 50)
    Brightness {
        #[arg(value_parser = clap::value_parser!(u8).range(
            iasis_protocol::BRIGHTNESS_MIN as i64..=iasis_protocol::BRIGHTNESS_MAX as i64
        ))]
        percent: u8,
    },
    /// Switch a port on or off
    Power {
        #[arg(value_parser = parse_port)]
        port: Port,
        #[arg(value_enum)]
        state: Switch,
    },
    /// Put the selected devices into DFU mode
    Dfu {
        /// Port numbers, separated by commas
        #[arg(value_delimiter = ',', value_parser = parse_port, required = true)]
        ports: Vec<Port>,
    },
    /// Restart the selected devices
    Reboot {
        /// Port numbers, separated by commas
        #[arg(value_delimiter = ',', value_parser = parse_port, required = true)]
        ports: Vec<Port>,
    },
    /// Map or unmap Apple Debug USB on a port
    DebugUsb {
        #[arg(value_parser = parse_port)]
        port: Port,
        #[arg(value_enum)]
        state: Switch,
    },
}

#[derive(Args)]
struct Restore {
    /// Ports to identify for restore, separated by commas
    #[arg(long, value_delimiter = ',', value_parser = parse_port, required = true)]
    ports: Vec<Port>,
    /// Erase the identified devices without an interactive confirmation
    #[arg(long)]
    yes: bool,
    /// Use the newest signed release even if an older signed image is stored locally
    #[arg(long)]
    latest: bool,
    #[command(flatten)]
    options: RestoreFlags,
}

/// Restore settings to change, or to override for one restore. Settings left out keep their
/// current value.
#[derive(Args)]
struct RestoreFlags {
    /// Shut down Macs after erasing them
    #[arg(long, value_enum)]
    shutdown_macs: Option<Switch>,
    /// Advance iPhone and iPad setup after erasing them
    #[arg(long, value_enum)]
    advance_setup: Option<Switch>,
    #[command(flatten)]
    setup: SetupFlags,
}

impl From<RestoreFlags> for RestoreOptions {
    fn from(flags: RestoreFlags) -> Self {
        Self {
            shutdown_macs: flags.shutdown_macs.map(Switch::on),
            advance_setup: flags.advance_setup.map(Switch::on),
            setup: flags.setup.into(),
        }
    }
}

#[derive(Args)]
struct SetupFlags {
    /// Device language for Setup Assistant (for example, en-AU)
    #[arg(long)]
    language: Option<String>,
    /// Regional format for Setup Assistant (for example, en_AU)
    #[arg(long)]
    locale: Option<String>,
    /// Request Automated Device Enrollment during setup
    #[arg(long, value_enum)]
    enroll: Option<Switch>,
}

impl From<SetupFlags> for SetupChoices {
    fn from(flags: SetupFlags) -> Self {
        Self {
            language: flags.language,
            locale: flags.locale,
            enroll: flags.enroll.map(Switch::on),
        }
    }
}

#[derive(Args)]
struct Revive {
    /// Ports to revive, separated by commas
    #[arg(long, value_delimiter = ',', value_parser = parse_port, required = true)]
    ports: Vec<Port>,
    /// Use the newest signed release even if an older signed image is stored locally
    #[arg(long)]
    latest: bool,
}

#[derive(Subcommand)]
enum SupervisionCommand {
    /// Generate an identity for this host when it has none
    Create,
    /// Export the supervising host certificate for an enrollment profile
    Certificate { file: PathBuf },
    /// Back up the certificate and private key in an encrypted PKCS #12 file
    Export { file: PathBuf },
    /// Replace this host's identity from a PKCS #12 file
    Import { file: PathBuf },
}

#[derive(Subcommand)]
enum ImagesCommand {
    /// Download the newest signed release for a model (e.g. iPad13,18)
    Fetch {
        model: String,
        /// Download a specific signed build (e.g. 26B131)
        #[arg(long)]
        build: Option<String>,
    },
    /// List signed releases for a model
    Releases { model: String },
    /// Verify and import a local IPSW
    Add { path: PathBuf },
    /// Delete an image or cancel its download
    Remove { image: String },
}

#[derive(Clone, Copy, ValueEnum)]
enum Switch {
    On,
    Off,
}

impl Switch {
    fn on(self) -> bool {
        matches!(self, Self::On)
    }
}

fn main() -> Result<()> {
    iasis::native::run_if_worker();
    iasis::logging::terminal();
    let cli = Cli::parse();
    let mut agent = Client::connect(&Home::locate()?)?;
    let state = agent.state()?;
    let selected = match (cli.serial, cli.hub.as_deref()) {
        (Some(serial), _) => Some(format!("{serial:016x}")),
        (None, Some(name)) => Some(named(&state, name)?),
        (None, None) => None,
    };
    let hub = || selected.clone().map_or_else(|| only(&state), Ok);
    match cli.command {
        None => overview(agent, selected.as_deref(), false),
        Some(Command::Watch) => overview(agent, selected.as_deref(), true),
        Some(Command::List) => {
            if state.hubs.is_empty() {
                println!("No Iasis hubs found.");
            }
            for view in &state.hubs {
                match &view.notice {
                    Some(notice) if view.ports.is_empty() => {
                        println!("{}  {notice}", view.serial);
                    }
                    _ => println!("{}  IasisOS {}", hub_name(view), view.firmware),
                }
            }
            Ok(())
        }
        Some(Command::Restore(options)) => restore(&mut agent, &state, &hub()?, options),
        Some(Command::Jobs { ids, watch }) => jobs(&mut agent, selected.as_deref(), &ids, watch),
        Some(Command::Revive(revive)) => {
            let hub = hub()?;
            power_warning(&state, &hub);
            submit(
                &mut agent,
                Request::Revive {
                    hubs: vec![selection(&state, &hub, &revive.ports)?],
                    latest: revive.latest,
                },
            )
        }
        Some(Command::AdvanceSetup { ports, setup }) => {
            let hub = hub()?;
            submit(
                &mut agent,
                Request::AdvanceSetup {
                    hubs: vec![selection(&state, &hub, &ports)?],
                    setup: setup.into(),
                },
            )
        }
        Some(Command::Images { command }) => images(&mut agent, command.as_ref()),
        Some(Command::Sharing { json }) => sharing(&state, json),
        Some(Command::Settings {
            sharing,
            restore,
            json,
        }) => settings(&mut agent, sharing, restore.into(), json),
        Some(Command::Supervision { command }) => supervision(&mut agent, command.as_ref()),
        Some(Command::Dfu { ports }) => dfu(&mut agent, &state, &hub()?, &ports),
        Some(Command::Reboot { ports }) => {
            agent.request(&Request::Reboot {
                hubs: vec![selection(&state, &hub()?, &ports)?],
            })?;
            for port in ports {
                println!(
                    "Restart requested on port {}. The device hasn't confirmed the restart.",
                    port.number()
                );
            }
            Ok(())
        }
        Some(Command::Power { port, state }) => {
            agent.request(&Request::Power {
                hub: hub()?,
                port: port.number(),
                on: matches!(state, Switch::On),
            })?;
            println!("{}", power_text(port, state));
            Ok(())
        }
        Some(Command::DebugUsb { port, state }) => {
            agent.request(&Request::DebugUsb {
                hub: hub()?,
                port: port.number(),
                on: matches!(state, Switch::On),
            })?;
            println!("{}", debug_usb_text(port, state));
            Ok(())
        }
        Some(Command::Rename { name }) => agent.request(&Request::Rename { hub: hub()?, name }),
        Some(Command::Brightness { percent }) => agent.request(&Request::Brightness {
            hub: hub()?,
            percent,
        }),
        Some(Command::Update { file }) => {
            let hub = hub()?;
            let session = state
                .hubs
                .iter()
                .find(|view| view.serial == hub)
                .and_then(|view| view.session);
            let writing = progress::waiting("Writing IasisOS");
            match file {
                Some(file) => {
                    // The service may run under a different account. Send the archive over
                    // the socket.
                    firmware(Some(&file))?;
                    let mut image = File::open(&file)?;
                    let bytes = image.metadata()?.len();
                    agent.upload(
                        &Request::Update {
                            hub: hub.clone(),
                            bytes: Some(bytes),
                        },
                        &mut image,
                    )?;
                }
                None => agent.request(&Request::Update {
                    hub: hub.clone(),
                    bytes: None,
                })?,
            }
            writing.finish_and_clear();
            running(&mut agent, &hub, session)
        }
        Some(Command::Report { file }) => {
            let report = match agent.ask(&Request::Report)? {
                Reply::Report(report) => report,
                Reply::Error(error) => bail!(error),
                _ => bail!("The agent returned no report"),
            };
            if file.as_deref() == Some(Path::new("-")) {
                return match io::stdout().write_all(report.as_bytes()) {
                    // The reader, such as `head`, has enough.
                    Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
                    written => Ok(written?),
                };
            }
            let file = file.unwrap_or_else(|| {
                let made = Local::now().format("%Y%m%d-%H%M%S");
                format!("iasis-report-{made}.log").into()
            });
            std::fs::write(&file, report).with_context(|| format!("writing {}", file.display()))?;
            println!("Saved {}", file.display());
            Ok(())
        }
        Some(Command::Status { json, watch }) => {
            let hub = hub()?;
            loop {
                let status = diagnostics(&mut agent, &hub)?.status;
                if json {
                    println!("{}", serde_json::to_string(&status)?);
                } else {
                    print_status(&status);
                }
                io::stdout().flush()?;
                if !watch {
                    return Ok(());
                }
                thread::sleep(Duration::from_secs(1));
            }
        }
        Some(Command::Ports { json, watch }) => {
            let hub = hub()?;
            loop {
                let diagnostics = diagnostics(&mut agent, &hub)?;
                if json {
                    let mut ports = serde_json::to_value(&diagnostics)?;
                    if let Some(fields) = ports.as_object_mut() {
                        fields.remove("status");
                    }
                    println!("{ports}");
                } else {
                    print_ports(&diagnostics);
                }
                io::stdout().flush()?;
                if !watch {
                    return Ok(());
                }
                thread::sleep(Duration::from_secs(1));
            }
        }
    }
}

fn only(state: &State) -> Result<String> {
    match state.hubs.as_slice() {
        [view] => Ok(view.serial.clone()),
        [] => bail!("No Iasis hubs connected"),
        views => {
            let mut text = "Select a connected hub with --hub NAME or --serial SERIAL:".to_owned();
            for view in views {
                text.push_str(&format!("\n  {}", hub_name(view)));
            }
            bail!(text)
        }
    }
}

fn hub_name(view: &HubView) -> String {
    let name = if view.name.is_empty() {
        "(unnamed)"
    } else {
        view.name.as_str()
    };
    format!("{}  {name}", view.serial)
}

fn power_text(port: Port, state: Switch) -> String {
    format!(
        "Port {} power {}. Run `iasis status` to check the power supply and connected device.",
        port.number(),
        match state {
            Switch::On => "enabled",
            Switch::Off => "disabled",
        }
    )
}

fn debug_usb_text(port: Port, state: Switch) -> String {
    format!(
        "Port {} Debug USB {}.",
        port.number(),
        match state {
            Switch::On => "on",
            Switch::Off => "off",
        }
    )
}

fn firmware(file: Option<&Path>) -> Result<update::Image> {
    match file {
        Some(file) => {
            update::Image::parse(&std::fs::read(file).with_context(|| file.display().to_string())?)
        }
        None => update::Image::parse(
            update::bundled().context("This build has no bundled IasisOS. Specify a UF2 file.")?,
        ),
    }
}

/// Require exactly one match for a case-insensitive hub name.
fn named(state: &State, name: &str) -> Result<String> {
    ensure!(!name.is_empty(), "Use --serial to select an unnamed hub");
    let hits: Vec<_> = state
        .hubs
        .iter()
        .filter(|view| view.name.eq_ignore_ascii_case(name))
        .collect();
    match hits.as_slice() {
        [view] => Ok(view.serial.clone()),
        [] => bail!("No connected hub named {name:?}. Run `iasis list` to see the available hubs."),
        _ => bail!("Several hubs are named {name:?}. Use --serial to select one."),
    }
}

fn diagnostics(agent: &mut Client, hub: &str) -> Result<Diagnostics> {
    match agent.ask(&Request::Diagnostics { hub: hub.into() })? {
        Reply::Diagnostics(diagnostics) => Ok(*diagnostics),
        Reply::Error(error) => bail!(error),
        _ => bail!("The agent returned no diagnostics"),
    }
}

fn print_ports(diagnostics: &Diagnostics) {
    if let Some(speed) = diagnostics.upstream_mbps {
        println!("upstream {speed} Mb/s");
    }
    for (port, status) in diagnostics.ports.iter().zip(&diagnostics.status.ports) {
        println!("port {}  {}", port.number, port.assessment);
        if let Some(link) = status.link {
            if link == Link::Down && !port.devices.is_empty() {
                println!("  hub reports no link");
            } else {
                println!("  link {}", link_text(link));
            }
        }
        let superspeed = match &port.superspeed {
            Companion::Mapped { topology } => path_text(&topology.bus, &topology.port_chain),
            Companion::Unavailable => "unavailable".into(),
            Companion::Ambiguous => "ambiguous".into(),
        };
        println!("  SuperSpeed companion {superspeed}");
        for device in &port.devices {
            println!("  {}", device_text(device));
        }
    }
}

fn device_text(device: &UsbDevice) -> String {
    let mut text = format!(
        "{:04x}:{:04x}  {}  {:?}",
        device.vendor_id,
        device.product_id,
        path_text(&device.topology.bus, &device.topology.port_chain),
        device.speed
    );
    for name in [&device.product, &device.serial_number]
        .into_iter()
        .flatten()
    {
        text.push_str(&format!("  {name:?}"));
    }
    if let Some(AppleUsb { mode, model, ecid }) = &device.apple {
        text.push_str(&format!("  {}", identity::mode_name(*mode)));
        for detail in [model, ecid].into_iter().flatten() {
            text.push_str(&format!(" {detail}"));
        }
    }
    text
}

/// A bus and port chain as `bus-1.2.3`.
fn path_text(bus: &str, chain: &[u8]) -> String {
    let chain: Vec<String> = chain.iter().map(u8::to_string).collect();
    format!("{bus}-{}", chain.join("."))
}

/// The boot ROM disconnects during an update. Wait for a new session before checking the
/// version.
fn running(agent: &mut Client, hub: &str, before: Option<u32>) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut reply = Some(agent.ask(&Request::Watch)?);
    while let Some(Reply::State(state)) = reply {
        if let Some(view) = state
            .hubs
            .iter()
            .find(|view| view.serial == hub && !view.ports.is_empty() && view.session != before)
        {
            println!("IasisOS {} is running.", view.firmware);
            return Ok(());
        }
        reply = agent.receive_by(deadline)?;
    }
    println!("IasisOS written. The agent hasn't reconnected to the hub yet.");
    Ok(())
}

fn link_text(link: Link) -> &'static str {
    match link {
        Link::Down => "none",
        Link::Usb2 => "USB 2",
        Link::Usb3 => "USB 3",
    }
}

fn agent_text(state: &State) -> String {
    let mut text = String::new();
    if state.hubs.is_empty() {
        text.push_str("No Iasis hubs found.\n");
    }
    for hub in &state.hubs {
        text.push_str(&hub_text(hub));
    }
    if let Some(fetch) = fetch_text(state, 1) {
        text.push_str(&fetch);
        text.push('\n');
    }
    for missing in &state.missing {
        if state
            .hubs
            .iter()
            .flat_map(|hub| &hub.ports)
            .any(|port| port.needs.as_ref() == Some(&missing.id))
        {
            match &missing.url {
                Some(url) => text.push_str(&format!("{} Get it from {url}\n", missing.reason)),
                None => text.push_str(&format!("{}\n", missing.reason)),
            }
        }
    }
    text
}

/// Round to the progress interval to avoid printing every byte count.
fn fetch_text(state: &State, step: u64) -> Option<String> {
    let fetch = state.images.fetch.as_ref()?;
    let percent = fetch.done * 100 / fetch.bytes.max(1) / step * step;
    let mut text = format!("Fetching {} ({}): {percent}%", fetch.version, fetch.build);
    let waiting = state
        .hubs
        .iter()
        .flat_map(|hub| &hub.ports)
        .filter(|port| port.awaiting.as_deref() == Some(fetch.id.as_str()))
        .count();
    match waiting {
        0 => {}
        1 => text.push_str(", 1 device waiting"),
        waiting => text.push_str(&format!(", {waiting} devices waiting")),
    }
    Some(text)
}

fn hub_text(hub: &HubView) -> String {
    if hub.ports.is_empty() {
        let reason = match &hub.update {
            Some(update) if update.required => format!(
                "IasisOS {} is incompatible with this agent. Run `iasis --serial {} update`.",
                hub.firmware, hub.serial
            ),
            _ => hub.notice.clone().unwrap_or_default(),
        };
        return format!("{}  {reason}\n", hub.serial);
    }
    let supply = match (hub.supply, hub.pool) {
        (Supply::Brick, Some(pool)) => {
            format!("power supply, {} W for targets", pool.budget_mw / 1000)
        }
        (Supply::Brick, None) => "power supply".into(),
        (Supply::Host, _) => "host power".into(),
        (Supply::Off, _) => "USB power off".into(),
    };
    let host = match (hub.host, hub.restores) {
        (true, true) => "host attached, restores ready",
        (true, false) => "host attached",
        _ => "no host session",
    };
    let id = if hub.name.is_empty() {
        hub.serial.clone()
    } else {
        format!("{}  {}", hub.name, hub.serial)
    };
    let mut text = format!("{id}  {supply}  {host}");
    if let Some(speed) = hub.upstream_mbps {
        text.push_str(&format!("  upstream {speed} Mb/s"));
    }
    if let Some(update) = &hub.update {
        text.push_str(&format!("  IasisOS {} available", update.version));
    }
    text.push('\n');
    for port in &hub.ports {
        let line = format!(
            "  {}  {:<28} {:<33} {:<6} {:<23} {}",
            port.number,
            port_name(port),
            usb_text(port.usb, port.mode, port.ecid.as_deref()),
            port.link.map_or("", link_label),
            port.power.map(power_reading).unwrap_or_default(),
            activity(port),
        );
        text.push_str(line.trim_end());
        text.push('\n');
    }
    if let Some(notice) = &hub.notice {
        text.push_str(&format!("  {notice}\n"));
    }
    text
}

fn remaining_text(seconds: u32) -> String {
    if seconds < 60 {
        "Less than a minute remaining".into()
    } else {
        format!("About {} min remaining", (u64::from(seconds) + 30) / 60)
    }
}

fn step_text(step: &OperationStep, seconds: Option<u32>) -> String {
    let mut text = step.to_string();
    if step.state == StepState::Active {
        if let Some(progress) = &step.progress {
            text.push_str(&format!("  {}%  {}", progress.percent, progress.name));
            if let Some(seconds) = seconds {
                text.push_str(&format!("  {}", remaining_text(seconds)));
            }
        } else if matches!(step.kind, StepKind::Restore | StepKind::Revive) {
            text.push_str("  preparing");
        }
    }
    text
}

fn port_name(port: &PortView) -> &str {
    match &port.device {
        _ if !port.enabled => "off",
        Some(device) => device,
        None if !port.occupied => "empty",
        None if port.hint == Some(Hint::Identifying) => "identifying",
        None => "unknown device",
    }
}

fn activity(port: &PortView) -> String {
    if let Some(fault) = &port.fault {
        return fault.clone();
    }
    let step = port.run.as_ref().and_then(|run| {
        run.steps.iter().find(|s| {
            matches!(
                s.state,
                StepState::NotStarted
                    | StepState::Failed
                    | StepState::Unconfirmed
                    | StepState::Active
                    | StepState::Pending
            ) || matches!(s.erase, Some(iasis_api::EraseVerdict::Failed { .. }))
        })
    });
    if let Some(step) = step {
        return step_text(
            step,
            iasis_api::selected_restore_remaining_secs([port], Utc::now()),
        );
    }
    if let Some(job) = port.job.filter(|job| job.phase != RestorePhase::Reported) {
        return job_text(job).into();
    }
    match port.hint {
        Some(Hint::Restarting) => "restarting",
        Some(Hint::EnteringDfu) => "entering DFU",
        Some(Hint::DfuNotConfirmed) => "DFU not confirmed",
        Some(Hint::WaitingForImage) => "waiting for image",
        Some(Hint::ContinueOnDevice) => "continue on device",
        Some(Hint::WaitingForPower) => "waiting for power",
        Some(Hint::Unlock) => "unlock to identify device",
        Some(Hint::NotDfuPort) => "not the DFU port",
        Some(Hint::Identifying) | None => "",
    }
    .into()
}

fn job_text(job: Job) -> &'static str {
    match job.phase {
        RestorePhase::Preparing => "preparing",
        RestorePhase::Running if job.operation == Operation::Revive => "reviving",
        RestorePhase::Running => "restoring",
        RestorePhase::Reported => "completed",
        RestorePhase::Unconfirmed => "completion unknown",
        RestorePhase::Failed => "failed",
    }
}

fn usb_text(usb: Option<Usb>, mode: Option<AppleMode>, ecid: Option<&str>) -> String {
    let what = match usb {
        None => return String::new(),
        Some(Usb::Absent) => "not enumerated",
        Some(Usb::InterfaceUnavailable) => "USB interface unavailable on Windows",
        Some(Usb::Other) => "USB device",
        Some(Usb::Ambiguous) => "several USB devices",
        Some(Usb::Apple) => mode.map_or("Apple device", identity::mode_name),
    };
    match ecid {
        Some(ecid) => format!("{what} {ecid}"),
        None => what.into(),
    }
}

fn power_reading(power: PortPower) -> String {
    let kind = match power.source {
        PowerSource::Pd => "PD",
        PowerSource::Usb => "USB",
    };
    let current = match power.milliamps {
        ma @ 1..1000 => format!("{ma} mA"),
        ma => format!("{} A", f64::from(ma) / 1000.0),
    };
    let watts = f64::from(u32::from(power.millivolts) * u32::from(power.milliamps)) / 1_000_000.0;
    format!(
        "{kind} {} V {current} ({watts} W)",
        f64::from(power.millivolts) / 1000.0
    )
}

fn link_label(link: UsbLink) -> &'static str {
    match link {
        UsbLink::Usb => "USB",
        UsbLink::Usb2 => "USB 2",
        UsbLink::Usb3 => "USB 3",
    }
}

fn show(text: &str, watch: bool) -> Result<()> {
    if watch && io::stdout().is_terminal() {
        print!("\x1b[H\x1b[J");
    }
    print!("{text}");
    io::stdout().flush()?;
    Ok(())
}

fn overview(mut agent: Client, hub: Option<&str>, watch: bool) -> Result<()> {
    let mut reply = agent.ask(&if watch {
        Request::Watch
    } else {
        Request::State
    })?;
    loop {
        match reply {
            Reply::State(mut state) => {
                state
                    .hubs
                    .retain(|view| hub.is_none_or(|hub| view.serial == hub));
                show(&agent_text(&state), watch)?;
            }
            Reply::Error(error) => bail!(error),
            _ => {}
        }
        if !watch {
            return Ok(());
        }
        reply = agent.receive()?;
    }
}

fn device_dfu(row: &PortView) -> bool {
    matches!(row.mode, Some(AppleMode::Dfu | AppleMode::KisDfu))
}

fn dfu_target<'a>(
    state: &'a State,
    selected: &Selection,
    target: &Target,
) -> Option<(&'a HubView, &'a PortView)> {
    if let Some(expected) = target.ecid {
        let mut matches = state.hubs.iter().flat_map(|hub| {
            hub.ports.iter().filter_map(move |row| {
                (row.mode.is_some_and(|mode| mode != AppleMode::PortDfu)
                    && row.ecid.as_deref().and_then(|id| parse_serial(id).ok()) == Some(expected))
                .then_some((hub, row))
            })
        });
        let found = matches.next()?;
        return matches.next().is_none().then_some(found);
    }
    let hub = state
        .hubs
        .iter()
        .find(|hub| hub.serial == selected.hub && hub.session == Some(selected.session))?;
    let row = hub.ports.get(target.port.index())?;
    (row.generation == target.generation).then_some((hub, row))
}

/// Observe device DFU on USB after signalling. Port DFU belongs to the port controller.
fn dfu(agent: &mut Client, state: &State, hub: &str, ports: &[Port]) -> Result<()> {
    let selected = selection(state, hub, ports)?;
    let view = state
        .hubs
        .iter()
        .find(|view| view.serial == hub)
        .context("The hub is disconnected")?;
    let mut pending = Vec::new();
    let mut signal = Vec::new();
    for target in &selected.targets {
        let row = &view.ports[target.port.index()];
        if device_dfu(row) {
            println!("Port {} is in DFU.", row.number);
            continue;
        }
        if row.mode == Some(AppleMode::PortDfu) {
            println!(
                "Port {} controller is in DFU. Waiting for the device.",
                row.number
            );
        } else {
            signal.push(*target);
        }
        pending.push(*target);
    }
    if pending.is_empty() {
        return Ok(());
    }
    if !signal.is_empty() {
        agent.request(&Request::Dfu {
            hubs: vec![Selection {
                targets: signal,
                ..selected.clone()
            }],
        })?;
    }
    let waiting = progress::waiting("Waiting for USB DFU");
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut failed = Vec::new();
    let mut reply = Some(agent.ask(&Request::Watch)?);
    while let Some(update) = reply {
        let state = match update {
            Reply::State(state) => state,
            Reply::Error(error) => bail!(error),
            _ => bail!("The agent returned no device state"),
        };
        pending.retain(|target| {
            let Some((location, row)) = dfu_target(&state, &selected, target) else {
                return true;
            };
            if device_dfu(row) {
                let identity = target
                    .ecid
                    .map_or_else(String::new, |id| format!("ECID {id:016x}  "));
                waiting.suspend(|| {
                    println!(
                        "{identity}{} port {} is in DFU.",
                        location.serial, row.number
                    )
                });
                return false;
            }
            if row.fault.is_some() || row.hint == Some(Hint::DfuNotConfirmed) {
                failed.push(format!(
                    "{} port {}  {}",
                    location.serial,
                    row.number,
                    activity(row)
                ));
                return false;
            }
            true
        });
        if pending.is_empty() {
            break;
        }
        reply = agent.receive_by(deadline)?;
    }
    waiting.finish_and_clear();
    for target in pending {
        failed.push(match target.ecid {
            Some(ecid) => format!("ECID {ecid:016x} did not appear in device DFU"),
            None => format!(
                "Could not confirm device DFU for the attachment on port {}",
                target.port.number()
            ),
        });
    }
    ensure!(failed.is_empty(), "{}", failed.join("\n"));
    Ok(())
}

fn settings(
    agent: &mut Client,
    sharing: Option<Switch>,
    restore: RestoreOptions,
    json: bool,
) -> Result<()> {
    if let Some(sharing) = sharing {
        agent.request(&Request::Sharing {
            enabled: sharing.on(),
        })?;
    }
    if !restore.is_empty() {
        agent.request(&Request::RestoreSettings(restore))?;
    }
    let state = agent.state()?;
    let settings = &state.restore_settings;
    if json {
        let shown = serde_json::json!({
            "sharing": state.sharing.as_ref().map(|sharing| sharing.enabled),
            "restore_settings": settings,
        });
        println!("{}", serde_json::to_string_pretty(&shown)?);
        return Ok(());
    }
    // Each row is named for the option that changes it.
    let switch = |on: bool| if on { "on" } else { "off" };
    if let Some(sharing) = &state.sharing {
        println!("{:<15}{}", "sharing", switch(sharing.enabled));
    }
    let setup = &settings.setup;
    for (option, value) in [
        ("shutdown-macs", switch(settings.shutdown_macs)),
        ("advance-setup", switch(settings.advance_setup)),
        ("language", &setup.region.language),
        ("locale", &setup.region.locale),
        ("enroll", switch(setup.enroll)),
    ] {
        println!("{option:<15}{value}");
    }
    Ok(())
}

fn sharing(state: &State, json: bool) -> Result<()> {
    let sharing = state
        .sharing
        .as_ref()
        .context("This host can't share its internet connection over USB")?;
    if json {
        println!("{}", serde_json::to_string_pretty(sharing)?);
        return Ok(());
    }
    println!(
        "USB Internet Sharing {}",
        if sharing.ready {
            "ready"
        } else if sharing.enabled {
            "on (inactive)"
        } else {
            "off"
        }
    );
    if let Some(problem) = &sharing.problem {
        println!("{problem}");
    }
    for target in &sharing.ports {
        println!(
            "{}  port {}  {}",
            target.hub,
            target.port,
            target
                .problem
                .as_deref()
                .unwrap_or(if target.active { "sharing" } else { "starting" })
        );
    }
    Ok(())
}

fn supervision(agent: &mut Client, command: Option<&SupervisionCommand>) -> Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use sha2::Digest;
    use zeroize::Zeroize;
    match command {
        Some(SupervisionCommand::Create) => agent.request(&Request::CreateSupervision)?,
        Some(SupervisionCommand::Import { file }) => {
            let archive =
                std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
            let mut request = Request::ImportSupervision {
                pkcs12: STANDARD.encode(archive),
                password: rpassword::prompt_password("Password: ")?,
            };
            let imported = agent.request(&request);
            if let Request::ImportSupervision { password, .. } = &mut request {
                password.zeroize();
            }
            imported?;
        }
        Some(SupervisionCommand::Export { file }) => {
            let mut password = rpassword::prompt_password("Password: ")?;
            let mut again = rpassword::prompt_password("Confirm password: ")?;
            let same = password == again;
            again.zeroize();
            if !same {
                password.zeroize();
                bail!("The passwords don't match");
            }
            let mut request = Request::ExportSupervision { password };
            let reply = agent.ask(&request);
            if let Request::ExportSupervision { password } = &mut request {
                password.zeroize();
            }
            let archive = match reply? {
                Reply::Supervision(archive) => STANDARD.decode(archive)?,
                Reply::Error(error) => bail!(error),
                _ => bail!("The agent returned no supervision identity"),
            };
            // A new temporary file is open to its owner alone.
            let mut saved = tempfile::NamedTempFile::new_in(
                file.parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                    .unwrap_or(Path::new(".")),
            )?;
            saved.write_all(&archive)?;
            saved
                .persist(file)
                .with_context(|| format!("writing {}", file.display()))?;
        }
        _ => {}
    }
    let supervision = agent.state()?.supervision;
    if let Some(problem) = supervision.problem {
        bail!(problem);
    }
    let certificate = supervision.certificate.context(
        "The agent has no supervision identity. Create one with `iasis supervision create` or \
         import one.",
    )?;
    let name = supervision.name.as_deref().unwrap_or("Unnamed identity");
    let certificate = STANDARD.decode(certificate)?;
    if let Some(SupervisionCommand::Certificate { file }) = command {
        std::fs::write(file, &certificate)
            .with_context(|| format!("writing {}", file.display()))?;
    }
    let fingerprint = sha2::Sha256::digest(&certificate)
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(":");
    println!("{name}\nSHA-256 {fingerprint}");
    Ok(())
}

fn images(agent: &mut Client, command: Option<&ImagesCommand>) -> Result<()> {
    match command {
        Some(ImagesCommand::Fetch { model, build }) => agent.request(&Request::Download {
            model: model.clone(),
            build: build.clone(),
        })?,
        Some(ImagesCommand::Releases { model }) => {
            let reply = agent.ask(&Request::Releases {
                model: model.clone(),
            })?;
            match reply {
                Reply::Releases(releases) => {
                    for release in releases {
                        println!(
                            "{} ({})  {:.1} GB",
                            release.version,
                            release.build,
                            release.bytes as f64 / 1e9
                        );
                    }
                    return Ok(());
                }
                Reply::Error(error) => bail!(error),
                _ => bail!("The agent returned no release list"),
            }
        }
        Some(ImagesCommand::Add { path }) => import(agent, path)?,
        Some(ImagesCommand::Remove { image }) => agent.request(&Request::Remove {
            image: image.clone(),
        })?,
        None => {}
    }
    let images = agent.state()?.images;
    if images.images.is_empty() {
        println!("No images.");
    }
    for image in &images.images {
        let state = match (&image.error, &images.fetch) {
            (_, _) if image.ready => "ready".into(),
            (Some(error), _) => error.clone(),
            (None, Some(fetch)) if fetch.id == image.id => {
                format!("fetching {}%", fetch.done * 100 / fetch.bytes.max(1))
            }
            (None, _) => "queued for download".into(),
        };
        println!(
            "{}  {} {} ({})  {:.1} GB  {state}  {}{}",
            image.id,
            image.os,
            image.version,
            image.build,
            image.bytes as f64 / 1e9,
            image.models.first().map_or("", String::as_str),
            match image.models.len() {
                0 | 1 => String::new(),
                count => format!(" and {} more", count - 1),
            }
        );
    }
    Ok(())
}

fn import(agent: &mut Client, path: &Path) -> Result<()> {
    let mut file = File::open(path).with_context(|| path.display().to_string())?;
    let bytes = file.metadata()?.len();
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("the archive has no file name")?;
    let transfer = progress::transfer(
        bytes,
        format!("Sending {name}"),
        "Checking the archive".into(),
    );
    agent.upload(
        &Request::Import {
            name: name.into(),
            bytes,
        },
        &mut transfer.read(&mut file),
    )?;
    transfer.bar.finish_and_clear();
    println!("Added {name} to the image library.");
    Ok(())
}

fn power_warning(state: &State, hub: &str) {
    if let Some(warning) = state
        .hubs
        .iter()
        .find(|h| h.serial == hub)
        .and_then(|h| h.restore_power_warning.as_deref())
    {
        eprintln!("{warning}");
    }
}

fn restore(agent: &mut Client, state: &State, hub: &str, options: Restore) -> Result<()> {
    ensure!(
        options.yes || (io::stdin().is_terminal() && io::stderr().is_terminal()),
        "Erase confirmation requires a terminal. Use --yes for an unattended restore."
    );
    power_warning(state, hub);
    let hubs = vec![selection(state, hub, &options.ports)?];
    let waiting = progress::waiting("Identifying devices");
    let reply = agent.ask(&Request::Plan { hubs })?;
    waiting.finish_and_clear();
    let devices = match reply {
        Reply::Plan(devices) => devices,
        Reply::Error(error) => bail!(error),
        _ => bail!("The agent returned no restore selection"),
    };
    if devices.is_empty() {
        println!("No devices identified for restore.");
        return Ok(());
    }
    eprintln!("Restore will erase these devices:");
    for device in &devices {
        eprintln!(
            "  ECID {}  {} port {}",
            device.ecid, device.hub, device.port
        );
    }
    if !options.yes {
        eprint!("Erase and restore these devices? [y/N] ");
        io::stderr().flush()?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            println!("Restore cancelled.");
            return Ok(());
        }
    }
    submit(
        agent,
        Request::Restore {
            ecids: devices.into_iter().map(|device| device.ecid).collect(),
            latest: options.latest,
            options: options.options.into(),
        },
    )
}

fn submit(agent: &mut Client, request: Request) -> Result<()> {
    let ids = match agent.ask(&request)? {
        Reply::Jobs(ids) => ids,
        Reply::Error(error) => bail!(error),
        _ => bail!("The agent returned no job IDs"),
    };
    if ids.is_empty() {
        println!("No selected devices available.");
        return Ok(());
    }
    let numbers = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
    println!("Follow from another terminal with `iasis jobs {numbers} --watch`.");
    jobs(agent, None, &ids, true)
}

fn selection(state: &State, hub: &str, ports: &[Port]) -> Result<Selection> {
    let view = state
        .hubs
        .iter()
        .find(|b| b.serial == hub)
        .context("The hub is disconnected")?;
    let session = view
        .session
        .context("The agent is not connected to this hub")?;
    let targets = ports
        .iter()
        .map(|&port| {
            let row = view
                .ports
                .get(port.index())
                .with_context(|| format!("the hub has no port {}", port.number()))?;
            Ok(Target {
                port,
                generation: row.generation,
                ecid: row
                    .ecid
                    .as_deref()
                    .map(parse_serial)
                    .transpose()
                    .map_err(anyhow::Error::msg)?,
            })
        })
        .collect::<Result<_>>()?;
    Ok(Selection {
        hub: hub.into(),
        session,
        targets,
    })
}

fn record_text(job: &JobRecord) -> String {
    let device = job.device.as_deref().unwrap_or("Apple Device");
    let serial = job.serial.as_deref().unwrap_or("—");
    let mut text = format!(
        "Job {}  {device}  {serial}  {} port {}",
        job.id,
        job.hub,
        job.port.number()
    );
    for step in &job.run.steps {
        let seconds = iasis_api::restore_remaining_secs([step.estimated_completion_at], Utc::now());
        text.push_str(&format!("\n  {}", step_text(step, seconds)));
    }
    text
}

fn jobs(agent: &mut Client, hub: Option<&str>, ids: &[u64], watch: bool) -> Result<()> {
    let mut shown = HashMap::new();
    let mut pending = ids.to_vec();
    let mut success = true;
    let mut download = None;
    let mut selection_eta = None;
    let mut reply = agent.ask(&if watch {
        Request::Watch
    } else {
        Request::State
    })?;
    loop {
        let state = match reply {
            Reply::State(state) => state,
            Reply::Error(error) => bail!(error),
            _ => bail!("The agent returned no job state"),
        };
        let records: Vec<_> = state
            .jobs
            .iter()
            .filter(|job| hub.is_none_or(|hub| job.hub == hub))
            .filter(|job| ids.is_empty() || ids.contains(&job.id))
            .collect();
        for id in &pending {
            ensure!(
                records.iter().any(|job| job.id == *id),
                "Job {id} is unavailable in the agent's retained history for this selection"
            );
        }
        if records.is_empty() && !watch {
            println!("No jobs.");
        }
        shown.retain(|id, _| records.iter().any(|job| job.id == *id));
        for job in &records {
            let line = record_text(job);
            if shown.get(&job.id) != Some(&line) {
                println!("{line}");
                shown.insert(job.id, line);
            }
            if job.run.finished() {
                pending.retain(|id| *id != job.id);
                success &= job.run.succeeded();
            }
        }
        if !watch {
            return Ok(());
        }
        if !ids.is_empty() && pending.is_empty() {
            ensure!(success, "one or more selected jobs need attention");
            return Ok(());
        }
        let fetch = state
            .images
            .fetch
            .as_ref()
            .filter(|image| {
                records.iter().any(|job| {
                    state
                        .hubs
                        .iter()
                        .find(|hub| hub.serial == job.hub)
                        .and_then(|hub| hub.ports.get(job.port.index()))
                        .is_some_and(|row| {
                            row.run.as_ref() == Some(&job.run)
                                && row.awaiting.as_deref() == Some(&image.id)
                        })
                })
            })
            .and_then(|_| fetch_text(&state, 10));
        if let Some(text) = &fetch
            && fetch != download
        {
            println!("{text}");
        }
        download = fetch;
        if ids.len() > 1 {
            let estimates = records.iter().filter_map(|job| {
                let install = job.run.steps.iter().find(|step| {
                    matches!(step.kind, StepKind::Revive | StepKind::Restore)
                        && matches!(step.state, StepState::Pending | StepState::Active)
                })?;
                Some(
                    install
                        .progress
                        .as_ref()
                        .and(install.estimated_completion_at),
                )
            });
            let eta = iasis_api::restore_remaining_secs(estimates, Utc::now()).map(remaining_text);
            if let Some(text) = &eta
                && eta != selection_eta
            {
                println!("Selected jobs  {text}");
            }
            selection_eta = eta;
        }
        reply = agent
            .receive()
            .context("Disconnected while watching jobs")?;
    }
}

fn print_status(status: &Status) {
    let host_limiter = match status.host_limit_ma {
        0 => "off".into(),
        ma => format!("{ma} mA (upper limit)"),
    };
    println!(
        "supply {:?}  upstream host allowance {} mA  shared host-port limiter {}, FAULT {} ({} since boot)  host power short {}  isolated I²C branches {:02x}  recoveries {}  button {:?}",
        status.supply,
        status.host_allowance_ma,
        host_limiter,
        if status.host_limiter_fault {
            "asserted"
        } else {
            "clear"
        },
        status.host_limiter_assertions,
        status.host_power_short,
        status.i2c_isolated,
        status.i2c_recoveries,
        status.button
    );
    println!(
        "uptime {} ms  revision {}  reset 0x{:08x}  watchdog {}  retained update {}",
        status.uptime_ms,
        status.revision,
        status.reset_reason,
        status.watchdog_reason,
        status.retained_update
    );
    println!(
        "host {:?}  brightness {}%",
        status.host, status.settings.brightness
    );
    println!(
        "CM5 power {}  I²C root fault {}  timeouts {}  port capacity {}",
        status.side_power_enabled,
        status.i2c_root_fault,
        status.i2c_timeouts,
        status.available_ports
    );
    for port in Port::ALL {
        let state = &status.ports[port.index()];
        println!(
            "port {}  {:?}  {:?}  generation {}  VBUS {:?} mV ({})  allocated {} mW  Type-C {} mA  contract {} mV / {} mA  faults {:?}  error {:?}  command {} {:?}",
            port.number(),
            state.state,
            state.orientation,
            state.generation,
            state.vbus_mv,
            if state.vbus_ok {
                "holds"
            } else {
                "out of window"
            },
            state.allocated_mw,
            state.type_c_ma,
            state.contract_mv,
            state.contract_ma,
            state.faults,
            state.error,
            state.command_id,
            state.command_result
        );
        println!(
            "  PD hard resets sent {} received {}  write retries {}  requests rejected {}  fault recoveries {}",
            state.hard_resets_sent,
            state.hard_resets_received,
            state.pd_write_retries,
            state.requests_rejected,
            state.recoveries
        );
        if let Some(link) = state.link {
            println!("  link: {}", link_text(link));
        }
        if let Some(seen) = state.observed {
            let mode = match seen.usb {
                iasis_protocol::Usb::Apple(mode) => Some(mode),
                _ => None,
            };
            let ecid = state.ecid.map(|id| format!("{id:016x}"));
            println!(
                "  host sees: {}",
                usb_text(view::port_usb(state), mode, ecid.as_deref())
            );
        }
        if let Some(request) = state.request {
            println!(
                "  request: {:?} sent {} ms ago",
                request.action,
                status.uptime_ms.saturating_sub(request.at_ms)
            );
        }
        if let Some(mapped) = state.debug_usb_mapped {
            println!(
                "  reported Debug USB mapping: {}",
                if mapped { "on" } else { "off" }
            );
        }
        match state.debug_actions {
            DebugActions::Pending => {}
            DebugActions::Silent => println!("  debug actions: no answer"),
            DebugActions::Listed(list) => {
                let ids: Vec<_> = list
                    .iter()
                    .take_while(|id| **id != 0)
                    .map(|id| format!("{id:04x}"))
                    .collect();
                println!(
                    "  debug actions: {}  DFU {}  reboot {}",
                    ids.join(" "),
                    state.offers(PortAction::Dfu),
                    state.offers(PortAction::Reboot)
                );
            }
        }
        if let Some(fault) = state.fault_sample {
            println!(
                "  fault at {} ms in {:?}  VBUS {:?} mV  pins {:?}  prior {:?}  target {:?}",
                fault.uptime_ms,
                fault.state,
                fault.vbus_mv,
                fault.faults,
                fault.contract,
                fault.target
            );
        }
    }
    println!(
        "bus {:?} mV  input request {} mV  qualified allowance {:?} mA  allocated {} / {} mW",
        status.bus_mv,
        status.brick_requested_mv,
        status.ch224_current_50ma.map(|units| u16::from(units) * 50),
        status.allocated_mw(),
        status.charging_budget_mw
    );
    for (bank, ratio) in ["A", "B"].into_iter().zip(status.thermistor_ratio_ppm) {
        match ratio.and_then(view::temperature) {
            Some(celsius) => println!("hub temperature {bank}  {celsius:.1} °C"),
            None => println!("hub temperature {bank}  unavailable"),
        }
    }
    println!("RP2354 die  {}", view::die_temperature(status.rp_die_mc));
    println!(
        "upstream CC {:?}  orientation {:?}  error {:?}",
        status.upstream_cc, status.upstream_orientation, status.upstream_error
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Option<Command>, clap::Error> {
        Cli::try_parse_from(["iasis"].iter().chain(args)).map(|cli| cli.command)
    }

    #[test]
    fn options_override_only_what_they_name() {
        let Ok(Some(Command::Restore(plain))) = parse(&["restore", "--ports", "1"]) else {
            panic!("expected restore")
        };
        assert!(!plain.yes && RestoreOptions::from(plain.options).is_empty());
        // A setup choice doesn't turn on setup after the erase.
        let Ok(Some(Command::Restore(language))) =
            parse(&["restore", "--ports", "1", "--language", "fr-CA"])
        else {
            panic!("expected restore")
        };
        let options = RestoreOptions::from(language.options);
        assert_eq!(options.advance_setup, None);
        assert_eq!(options.setup.language.as_deref(), Some("fr-CA"));
        let Ok(Some(Command::AdvanceSetup { ports, setup })) =
            parse(&["advance-setup", "--ports", "1,2", "--enroll", "off"])
        else {
            panic!("expected advance-setup")
        };
        assert_eq!(ports, &Port::ALL[..2]);
        assert_eq!(SetupChoices::from(setup).enroll, Some(false));
        // Every switch takes an explicit value.
        assert!(parse(&["restore", "--ports", "1", "--shutdown-macs"]).is_err());
        assert!(parse(&["revive", "--ports", "1", "--shutdown-macs", "on"]).is_err());
    }

    #[test]
    fn settings_change_only_what_they_name() {
        let Ok(Some(Command::Settings {
            sharing, restore, ..
        })) = parse(&["settings", "--advance-setup", "on", "--locale", "en_AU"])
        else {
            panic!("expected settings")
        };
        let options = RestoreOptions::from(restore);
        assert!(sharing.is_none() && options.shutdown_macs.is_none());
        assert_eq!(options.advance_setup, Some(true));
        assert_eq!(options.setup.locale.as_deref(), Some("en_AU"));
        assert!(options.setup.language.is_none() && options.setup.enroll.is_none());
    }

    #[test]
    fn dfu_follows_a_known_ecid_and_rejects_port_controller_dfu() {
        let mut state: State =
            serde_json::from_str(include_str!("../../api/fixtures/state.json")).unwrap();
        let hub = state.hubs[0].serial.clone();
        state.hubs[0].ports[0].ecid = Some("000000000000005a".into());
        let selected = selection(&state, &hub, &[Port::ALL[0]]).unwrap();
        let target = selected.targets[0];
        let ecid = state.hubs[0].ports[0].ecid.take().unwrap();
        let row = &mut state.hubs[0].ports[0];
        row.ecid = Some("0000000000000001".into());
        row.mode = Some(AppleMode::Dfu);
        assert!(dfu_target(&state, &selected, &target).is_none());
        state.hubs[0].ports[0].ecid = None;
        assert!(dfu_target(&state, &selected, &target).is_none());

        let moved = &mut state.hubs[0].ports[1];
        moved.generation = target.generation + 1;
        moved.ecid = Some(ecid);
        moved.mode = Some(AppleMode::PortDfu);
        assert!(dfu_target(&state, &selected, &target).is_none());
        state.hubs[0].ports[1].mode = Some(AppleMode::KisDfu);
        assert_eq!(dfu_target(&state, &selected, &target).unwrap().1.number, 2);
    }

    #[test]
    fn unidentified_dfu_uses_the_selected_physical_attachment() {
        let mut state: State =
            serde_json::from_str(include_str!("../../api/fixtures/state.json")).unwrap();
        state.hubs[0].ports[0].ecid = None;
        let selected = selection(&state, &state.hubs[0].serial, &[Port::ALL[0]]).unwrap();
        let target = selected.targets[0];
        state.hubs[0].ports[0].mode = Some(AppleMode::PortDfu);
        assert!(!device_dfu(
            dfu_target(&state, &selected, &target).unwrap().1
        ));
        state.hubs[0].ports[0].mode = Some(AppleMode::Dfu);
        state.hubs[0].ports[0].ecid = Some("0000000000000001".into());
        assert!(dfu_target(&state, &selected, &target).is_some());
        state.hubs[0].ports[0].generation += 1;
        assert!(dfu_target(&state, &selected, &target).is_none());
        state.hubs[0].ports[0].generation = target.generation;
        state.hubs[0].session = None;
        assert!(dfu_target(&state, &selected, &target).is_none());
    }

    #[test]
    fn job_details_show_preparation_and_both_restore_results() {
        let mut record: JobRecord = serde_json::from_value(serde_json::json!({
            "id": 12,
            "device": "MacBook Air",
            "serial": "TESTMAC026",
            "hub": "0000000000000001",
            "port": 2,
            "run": {
                "ecid": "000000000000005a",
                "steps": [{"kind":"restore","state":"active"}]
            }
        }))
        .unwrap();
        let preparing = record_text(&record);
        assert!(preparing.contains("preparing"));
        assert!(!preparing.contains('%') && !preparing.contains("remaining"));
        let install = &mut record.run.steps[0];
        install.state = StepState::Complete;
        install.erase = Some(iasis_api::EraseVerdict::Failed {
            evidence: "device reports failure".into(),
        });
        assert!(record_text(&record).contains("device reports failure"));
    }

    #[test]
    fn a_reading_names_its_source_and_power() {
        let reading = |source, millivolts, milliamps| {
            power_reading(PortPower {
                source,
                millivolts,
                milliamps,
            })
        };
        assert_eq!(
            reading(PowerSource::Usb, 5_000, 900),
            "USB 5 V 900 mA (4.5 W)"
        );
        assert_eq!(
            reading(PowerSource::Pd, 20_000, 780),
            "PD 20 V 780 mA (15.6 W)"
        );
        assert_eq!(reading(PowerSource::Pd, 20_000, 0), "PD 20 V 0 A (0 W)");
    }
}
