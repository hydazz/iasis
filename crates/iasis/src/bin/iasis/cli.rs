//! The command tree.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use iasis_api::{Port, RestoreOptions, SetupChoices};

#[derive(Parser)]
#[command(
    name = "iasis",
    about = "Control Iasis hubs and restore Apple devices",
    after_help = "Run without a command to show hubs and ports.\n\nReads cover every hub unless \
                  you name one. Commands that change something need the hub named when several \
                  are connected.\n\n`jobs follow`, and commands that start jobs, exit with \
                  status 1 if a job doesn't succeed. Jobs keep running if you stop following \
                  them."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Show hubs, ports and what each port is doing (the default)
    Status(Status),
    /// List, show and follow jobs
    #[command(args_conflicts_with_subcommands = true)]
    Jobs {
        #[command(subcommand)]
        command: Option<JobsCommand>,
        #[command(flatten)]
        list: View,
    },
    /// Erase devices and reinstall their operating systems
    #[command(
        after_help = "To identify a device, Iasis may restart it in DFU or recovery before asking to erase it."
    )]
    Restore(Restore),
    /// Revive devices without erasing user data
    Revive(Revive),
    /// Advance through Setup Assistant
    AdvanceSetup(AdvanceSetup),
    /// Put devices into DFU mode
    Dfu(Act),
    /// Restart devices
    Restart(Act),
    /// Show and control ports
    #[command(subcommand)]
    Port(PortCommand),
    /// List, show, rename and update hubs
    #[command(args_conflicts_with_subcommands = true)]
    Hub {
        #[command(subcommand)]
        command: Option<HubCommand>,
        #[command(flatten)]
        list: Json,
    },
    /// Save, apply and remove presets: every port's power policy under a name
    #[command(args_conflicts_with_subcommands = true)]
    Presets {
        #[command(subcommand)]
        command: Option<PresetsCommand>,
        #[command(flatten)]
        hub: HubArg,
        #[command(flatten)]
        json: Json,
    },
    /// List, download and manage restore images
    #[command(args_conflicts_with_subcommands = true)]
    Images {
        #[command(subcommand)]
        command: Option<ImagesCommand>,
        #[command(flatten)]
        list: View,
    },
    /// Show or change settings and restore defaults
    Settings(Settings),
    /// Manage the supervision identity
    Supervision {
        #[command(subcommand)]
        command: Option<SupervisionCommand>,
    },
    /// Save a diagnostic report: every hub as `hub show -v` shows it, then recent host and hub
    /// events
    Report {
        /// Where to save it (default: a dated file in this folder). Use - for standard output
        file: Option<PathBuf>,
    },
}

/// Narrows a command to one hub. Reads leave it out to cover every hub. Changes can leave it
/// out when only one hub is connected.
#[derive(Args, Clone, Default)]
pub struct HubArg {
    /// Hub name or serial number
    #[arg(long, value_name = "NAME|SERIAL")]
    pub hub: Option<String>,
}

#[derive(Args, Clone, Copy, Default)]
pub struct Json {
    /// Print JSON in the agent's own format
    #[arg(long)]
    pub json: bool,
}

/// How a read shows what it reads.
#[derive(Args, Clone, Copy, Default)]
pub struct View {
    /// Keep showing changes
    #[arg(long)]
    pub watch: bool,
    #[command(flatten)]
    pub json: Json,
}

#[derive(Args, Clone, Copy, Default)]
pub struct Yes {
    /// Don't ask before driving ports at a set voltage
    #[arg(long, short)]
    pub yes: bool,
}

#[derive(Args, Clone, Copy, Default)]
pub struct Verbose {
    /// Add the power, PD and USB evidence behind the details
    #[arg(long, short)]
    pub verbose: bool,
}

#[derive(Args, Default)]
pub struct Status {
    #[command(flatten)]
    pub hub: HubArg,
    #[command(flatten)]
    pub view: View,
}

#[derive(Subcommand)]
pub enum JobsCommand {
    /// List active and recent jobs (the default)
    List(View),
    /// Cancel a restore or revive while it waits for an image
    Cancel { id: u64 },
    /// Show jobs' steps and results
    Show {
        #[command(flatten)]
        ids: JobIds,
        #[command(flatten)]
        json: Json,
    },
    /// Follow jobs until they finish
    Follow {
        #[command(flatten)]
        ids: JobIds,
        /// Print the jobs as JSON, one line for each update
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args)]
pub struct JobIds {
    /// Job IDs, such as 7,8 or 7 8
    #[arg(value_delimiter = ',', required = true)]
    pub ids: Vec<u64>,
}

/// Ports on one hub that an action applies to.
#[derive(Args)]
pub struct Act {
    /// Port numbers, such as 1,3 or 1 3
    #[arg(value_delimiter = ',', value_parser = parse_port, required = true)]
    pub ports: Vec<Port>,
    #[command(flatten)]
    pub hub: HubArg,
}

/// How to treat the jobs an action starts.
#[derive(Args)]
pub struct Follow {
    /// Print the job IDs and return without following the jobs
    #[arg(long)]
    pub detach: bool,
    /// With --detach, print the job IDs as JSON
    #[arg(long, requires = "detach")]
    pub json: bool,
}

#[derive(Args)]
pub struct Restore {
    #[command(flatten)]
    pub act: Act,
    /// Erase without asking. The devices must still be the ones identified
    #[arg(long, short)]
    pub yes: bool,
    /// Prefer Apple's latest signed release over a stored image
    #[arg(long)]
    pub latest: bool,
    #[command(flatten)]
    pub options: RestoreFlags,
    #[command(flatten)]
    pub follow: Follow,
}

#[derive(Args)]
pub struct Revive {
    #[command(flatten)]
    pub act: Act,
    /// Prefer Apple's latest signed release over a stored image
    #[arg(long)]
    pub latest: bool,
    #[command(flatten)]
    pub follow: Follow,
}

#[derive(Args)]
pub struct AdvanceSetup {
    #[command(flatten)]
    pub act: Act,
    #[command(flatten)]
    pub setup: SetupFlags,
    #[command(flatten)]
    pub follow: Follow,
}

/// Restore settings to change, or to override for one restore. Settings left out keep their
/// current value.
#[derive(Args, Default)]
pub struct RestoreFlags {
    /// Shut down Macs after erasing them
    #[arg(long, value_enum, value_name = "ON|OFF")]
    pub shutdown_macs: Option<Switch>,
    /// Advance setup after erasing them
    #[arg(long, value_enum, value_name = "ON|OFF")]
    pub advance_setup: Option<Switch>,
    #[command(flatten)]
    pub setup: SetupFlags,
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

#[derive(Args, Default)]
pub struct SetupFlags {
    /// Device language, such as en-AU
    #[arg(long)]
    pub language: Option<String>,
    /// Regional format, such as en_AU
    #[arg(long)]
    pub locale: Option<String>,
    /// Request Automated Device Enrollment during setup
    #[arg(long, value_enum, value_name = "ON|OFF")]
    pub enroll: Option<Switch>,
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

#[derive(Subcommand)]
pub enum PortCommand {
    /// Show the device, link, power and job on each port
    Show {
        /// Port numbers (default: every port)
        #[arg(value_delimiter = ',', value_parser = parse_port)]
        ports: Vec<Port>,
        #[command(flatten)]
        hub: HubArg,
        #[command(flatten)]
        verbose: Verbose,
        #[command(flatten)]
        view: View,
    },
    /// Turn ports on, or retry a power fault
    On(Act),
    /// Turn off power and USB
    Off(Act),
    /// Disconnect power and USB, then wait for power to return
    Cycle(Act),
    /// Label a port, whatever is connected. An empty label clears it
    Label {
        #[arg(value_parser = parse_port)]
        port: Port,
        /// The new label, such as "Meters"
        label: String,
        #[command(flatten)]
        hub: HubArg,
    },
    /// Set how ports share power until the hub restarts
    #[command(group(clap::ArgGroup::new("policy").required(true).args(["auto", "limit", "priority", "supply"])))]
    Policy {
        /// Share power according to demand
        #[arg(long)]
        auto: bool,
        /// Cap new offers at this many watts (5-80)
        #[arg(long, value_name = "WATTS", value_parser = clap::value_parser!(u8).range(5..=80))]
        limit: Option<u8>,
        /// Favour the ports up to this many watts when devices compete (5-80)
        #[arg(long, value_name = "WATTS", value_parser = clap::value_parser!(u8).range(5..=80))]
        priority: Option<u8>,
        /// Drive the ports at this voltage and current limit, such as 12 1.5, whatever is
        /// connected
        #[arg(long, num_args = 2, value_names = ["VOLTS", "AMPS"], value_parser = parse_thousandths)]
        supply: Option<Vec<u16>>,
        #[command(flatten)]
        yes: Yes,
        #[command(flatten)]
        act: Act,
    },
    /// Map Debug USB to the port's USB 2 pair, or unmap it
    DebugUsb {
        #[arg(value_enum)]
        state: Switch,
        #[command(flatten)]
        act: Act,
    },
}

#[derive(Subcommand)]
pub enum HubCommand {
    /// List connected hubs (the default)
    List(Json),
    /// Show hubs' details (default: every hub)
    Show {
        /// Hub name or serial number
        hub: Option<String>,
        #[command(flatten)]
        verbose: Verbose,
        #[command(flatten)]
        view: View,
    },
    /// Name the hub. An empty name clears it
    #[command(allow_missing_positional = true)]
    Rename {
        /// Hub name or serial number (optional with one hub)
        hub: Option<String>,
        /// The new name, such as "Bench A"
        new_name: String,
    },
    /// Set the brightness of the hub's lights
    #[command(allow_missing_positional = true)]
    Brightness {
        /// Hub name or serial number (optional with one hub)
        hub: Option<String>,
        /// Percentage, from 10 to 100
        #[arg(value_parser = clap::value_parser!(u8).range(
            iasis_protocol::BRIGHTNESS_MIN as i64..=iasis_protocol::BRIGHTNESS_MAX as i64
        ))]
        percent: u8,
    },
    /// Install IasisOS. Disconnects all devices and restarts the hub
    ///
    /// Finish work on downstream hubs before updating. Specify a UF2 file to
    /// use it in place of the bundled image.
    Update {
        /// Hub name or serial number (optional with one running hub, serial required in boot ROM)
        hub: Option<String>,
        /// A UF2 file (default: the IasisOS bundled with this version)
        #[arg(long, value_name = "PATH")]
        file: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub enum PresetsCommand {
    /// List each hub's presets (the default)
    List {
        #[command(flatten)]
        hub: HubArg,
        #[command(flatten)]
        json: Json,
    },
    /// Store the ports' power policies under a name, replacing a preset of that name
    Save {
        /// Up to 16 characters, such as "Meters"
        #[arg(value_parser = parse_preset)]
        name: String,
        #[command(flatten)]
        hub: HubArg,
        #[command(flatten)]
        yes: Yes,
    },
    /// Rename a preset. It keeps its policies
    Rename {
        #[arg(value_parser = parse_preset)]
        name: String,
        /// Up to 16 characters
        #[arg(value_parser = parse_preset)]
        to: String,
        #[command(flatten)]
        hub: HubArg,
    },
    /// Give every port its policy from a preset
    Apply {
        #[arg(value_parser = parse_preset)]
        name: String,
        #[command(flatten)]
        hub: HubArg,
        #[command(flatten)]
        yes: Yes,
    },
    /// Choose the preset the hub starts with, before any host connects
    #[command(group(clap::ArgGroup::new("choice").required(true).args(["name", "none"])))]
    Boot {
        #[arg(value_parser = parse_preset)]
        name: Option<String>,
        /// Start with every port on Automatic
        #[arg(long)]
        none: bool,
        #[command(flatten)]
        hub: HubArg,
        #[command(flatten)]
        yes: Yes,
    },
    /// Delete a preset
    Remove {
        #[arg(value_parser = parse_preset)]
        name: String,
        #[command(flatten)]
        hub: HubArg,
    },
}

#[derive(Subcommand)]
pub enum ImagesCommand {
    /// List stored images and downloads (the default)
    List(View),
    /// Show an image's details
    Show {
        /// The image ID, or enough of its start to identify it
        id: String,
        #[command(flatten)]
        json: Json,
    },
    /// List the releases Apple signs for a model, newest first
    Releases {
        /// A model identifier, such as iPad13,18
        model: String,
        #[command(flatten)]
        json: Json,
    },
    /// Download a signed release for a model
    Download {
        /// A model identifier, such as iPad13,18
        model: String,
        /// The build to download (default: the newest signed build)
        #[arg(long)]
        build: Option<String>,
    },
    /// Check a local IPSW and add it to the stored images
    Import {
        /// An IPSW file
        file: PathBuf,
    },
    /// Cancel a download or dismiss its error
    Cancel {
        /// The image ID, or enough of its start to identify it
        id: String,
    },
    /// Retry a failed download
    Retry {
        /// The image ID, or enough of its start to identify it
        id: String,
    },
    /// Delete a stored image
    Remove {
        /// The image ID, or enough of its start to identify it
        id: String,
    },
}

#[derive(Args)]
pub struct Settings {
    /// Share the host's internet connection with devices on the hubs
    #[arg(long, value_enum, value_name = "ON|OFF")]
    pub sharing: Option<Switch>,
    /// Ask before setting a supply voltage or applying a preset that has one
    #[arg(long, value_enum, value_name = "ON|OFF")]
    pub confirm_supply: Option<Switch>,
    /// Ask before booting a hub with a preset that has a supply
    #[arg(long, value_enum, value_name = "ON|OFF")]
    pub confirm_boot_preset: Option<Switch>,
    #[command(flatten)]
    pub restore: RestoreFlags,
    #[command(flatten)]
    pub json: Json,
}

#[derive(Subcommand)]
pub enum SupervisionCommand {
    /// Create an identity when there is none
    Create,
    /// Save the certificate for an enrollment profile, in DER format
    Certificate { file: PathBuf },
    /// Back up the certificate and private key in a password-protected PKCS #12 file
    Export { file: PathBuf },
    /// Replace the identity with one from a PKCS #12 file
    Import { file: PathBuf },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Switch {
    On,
    Off,
}

impl Switch {
    pub fn on(self) -> bool {
        matches!(self, Self::On)
    }
}

/// The agent ignores space around a preset's name. Checks made here have to see the same name.
fn parse_preset(name: &str) -> Result<String, std::convert::Infallible> {
    Ok(name.trim().to_owned())
}

pub fn parse_port(value: &str) -> Result<Port, String> {
    value
        .parse::<u8>()
        .ok()
        .and_then(|number| Port::try_from(number).ok())
        .ok_or_else(|| "ports are numbered 1 to 5".into())
}

/// Read volts or amps to the nearest thousandth.
fn parse_thousandths(value: &str) -> Result<u16, String> {
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    let digits = format!("{whole}{fraction:0<3}");
    (fraction.len() <= 3)
        .then(|| digits.parse().ok())
        .flatten()
        .ok_or_else(|| "expected a number such as 12 or 1.5".into())
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn the_command_tree_is_consistent() {
        Cli::command().debug_assert();
    }

    fn parse(line: &str) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("iasis").chain(line.split_whitespace()))
    }

    fn ports(act: &Act) -> Vec<u8> {
        act.ports.iter().map(|port| port.number()).collect()
    }

    #[test]
    fn ports_are_positional_and_take_commas_or_spaces() {
        for line in ["restore 1,3", "restore 1 3", "restore 1,3 --hub Bench"] {
            let Some(Command::Restore(restore)) = parse(line).unwrap().command else {
                panic!("{line}");
            };
            assert_eq!(ports(&restore.act), [1, 3], "{line}");
        }
        let Some(Command::Port(PortCommand::Off(act))) =
            parse("port off 2,4 --hub 80000000A515000F")
                .unwrap()
                .command
        else {
            panic!("port off");
        };
        assert_eq!(ports(&act), [2, 4]);
        assert_eq!(act.hub.hub.as_deref(), Some("80000000A515000F"));
    }

    #[test]
    fn a_preset_is_named_as_the_agent_stores_it() {
        let line = ["iasis", "presets", "save", " Meters "];
        let Some(Command::Presets {
            command: Some(PresetsCommand::Save { name, .. }),
            ..
        }) = Cli::try_parse_from(line).unwrap().command
        else {
            panic!("presets save");
        };
        assert_eq!(name, "Meters");
    }

    #[test]
    fn cycle_targets_the_port_and_restart_targets_the_device() {
        assert!(matches!(
            parse("port cycle 2").unwrap().command,
            Some(Command::Port(PortCommand::Cycle(_)))
        ));
        assert!(matches!(
            parse("port on 2").unwrap().command,
            Some(Command::Port(PortCommand::On(_)))
        ));
        assert!(matches!(
            parse("restart 2").unwrap().command,
            Some(Command::Restart(_))
        ));
    }

    #[test]
    fn a_policy_is_one_explicit_choice() {
        for args in [
            "1 --priority 80",
            "1,2 --limit 5",
            "1 --auto",
            "1 --supply 12 1.5",
            "--supply 4.98 0.05 1,2",
        ] {
            assert!(parse(&format!("port policy {args}")).is_ok(), "{args}");
        }
        for args in [
            "1",
            "1 --priority 4",
            "1 --limit 81",
            "1 --auto --priority 10",
            "1 --priority 20 --limit 10",
            "1 --supply 12",
            "1 --supply 12.0005 1",
            "1 --supply 12 1 --auto",
        ] {
            assert!(parse(&format!("port policy {args}")).is_err(), "{args}");
        }
    }

    #[test]
    fn an_action_needs_its_ports_but_a_read_does_not() {
        for line in [
            "restore",
            "revive",
            "advance-setup",
            "dfu",
            "restart",
            "port on",
            "port off",
            "port cycle",
            "port policy --auto",
            "jobs show",
            "jobs follow",
        ] {
            assert!(parse(line).is_err(), "{line}");
        }
        for line in [
            "",
            "status",
            "port show",
            "port show -v --watch",
            "jobs",
            "jobs --watch",
            "jobs list --json",
            "hub",
            "hub --json",
            "hub show -v",
            "images",
            "images --watch",
        ] {
            assert!(parse(line).is_ok(), "{line}");
        }
        let error = parse("restore 6").err().unwrap().to_string();
        assert!(error.contains("ports are numbered 1 to 5"), "{error}");
    }

    #[test]
    fn json_on_an_action_needs_detach() {
        assert!(parse("restore 1 --json").is_err());
        assert!(parse("restore 1 --detach --json").is_ok());
    }

    #[test]
    fn options_override_only_what_they_name() {
        let Some(Command::Restore(restore)) =
            parse("restore 1 --advance-setup on --language fr-CA")
                .unwrap()
                .command
        else {
            panic!("restore");
        };
        let options = RestoreOptions::from(restore.options);
        assert_eq!(options.advance_setup, Some(true));
        assert_eq!(options.shutdown_macs, None);
        assert_eq!(options.setup.language.as_deref(), Some("fr-CA"));
        assert_eq!(options.setup.locale, None);
    }
}
