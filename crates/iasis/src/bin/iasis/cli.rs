//! The command tree.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use iasis_api::{Port, RestoreOptions, SetupChoices};

#[derive(Parser)]
#[command(
    name = "iasis",
    about = "Control Iasis hubs and restore Apple devices",
    after_help = "Run without a command to show hubs and ports.\n\nCommands that follow jobs exit \
                  with status 1 if a job doesn't succeed. Jobs keep running if you stop \
                  following them."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Show hubs, ports and what each port is doing (the default)
    Status(Status),
    /// Show active and recent jobs, or follow them
    Jobs(Jobs),
    /// Erase devices and reinstall their operating systems
    #[command(
        after_help = "To identify a device, Iasis may restart it in DFU or recovery before asking to erase it."
    )]
    Restore(Restore),
    /// Revive devices without erasing user data
    Revive(Revive),
    /// Advance setup on iPhones and iPads
    AdvanceSetup(AdvanceSetup),
    /// Put devices into DFU mode
    Dfu(Act),
    /// Restart devices
    Reboot(Act),
    /// Show ports and control power, charging or Apple Debug USB
    #[command(subcommand)]
    Port(PortCommand),
    /// List, show, rename and update hubs
    #[command(subcommand)]
    Hub(HubCommand),
    /// Manage restore images
    Images {
        #[command(subcommand)]
        command: Option<ImagesCommand>,
    },
    /// Show or change this computer's settings and restore defaults
    Settings(Settings),
    /// Manage this computer's supervision identity
    Supervision {
        #[command(subcommand)]
        command: Option<SupervisionCommand>,
    },
    /// Show a hub's power, PD and USB diagnostics
    Diagnostics(Diagnostics),
    /// Save a diagnostic report with recent host and hub events
    Report {
        /// Where to save it (default: a dated file in this folder). Use - for standard output
        file: Option<PathBuf>,
    },
}

/// Selects one hub. It can be left out when only one hub is connected.
#[derive(Args, Clone, Default)]
pub struct HubArg {
    /// The hub's name or serial number
    #[arg(long, value_name = "NAME|SERIAL")]
    pub hub: Option<String>,
}

#[derive(Args)]
pub struct Status {
    /// Show only this hub
    #[arg(long, value_name = "NAME|SERIAL")]
    pub hub: Option<String>,
    /// Keep showing changes
    #[arg(long)]
    pub watch: bool,
    /// Print JSON in the agent's own format
    #[arg(long)]
    pub json: bool,
}

#[derive(Args)]
pub struct Jobs {
    /// Job IDs (default: every job the agent still holds)
    #[arg(value_delimiter = ',')]
    pub ids: Vec<u64>,
    /// Follow the selected jobs until they finish, or keep showing every job
    #[arg(long)]
    pub watch: bool,
    /// Print JSON in the agent's own format
    #[arg(long)]
    pub json: bool,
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
    /// Advance iPhone and iPad setup after erasing them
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
        /// Print JSON in the agent's own format
        #[arg(long)]
        json: bool,
    },
    /// Switch ports on or off
    Power {
        #[arg(value_enum)]
        state: Switch,
        #[command(flatten)]
        act: Act,
    },
    /// Disconnect and restore power while keeping the port's allocation
    Reconnect(Act),
    /// Set a charging preference (5-60 W) for up to 10 minutes
    #[command(group(clap::ArgGroup::new("charging").required(true).args(["priority", "limit", "auto"])))]
    Charge {
        /// Prefer this many watts after funding starts and protected contracts
        #[arg(long, value_name = "WATTS", value_parser = clap::value_parser!(u8).range(5..=60))]
        priority: Option<u8>,
        /// Limit the offer in watts. Reconnect to lower an existing USB-C starting current
        #[arg(long, value_name = "WATTS", value_parser = clap::value_parser!(u8).range(5..=60))]
        limit: Option<u8>,
        /// Return to automatic allocation
        #[arg(long)]
        auto: bool,
        #[command(flatten)]
        act: Act,
    },
    /// Map Apple Debug USB to the port's USB 2 pair, or unmap it
    DebugUsb {
        #[arg(value_enum)]
        state: Switch,
        #[command(flatten)]
        act: Act,
    },
}

#[derive(Subcommand)]
pub enum HubCommand {
    /// List connected hubs
    List {
        /// Print JSON in the agent's own format
        #[arg(long)]
        json: bool,
    },
    /// Show a hub's power supply, firmware and settings
    Show {
        /// Hub name or serial number (optional with one hub)
        hub: Option<String>,
        /// Print JSON in the agent's own format
        #[arg(long)]
        json: bool,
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
    /// Install the bundled IasisOS or a UF2 file. The ports lose power briefly
    Update {
        /// Name or serial (optional for one running hub, serial required in boot ROM)
        hub: Option<String>,
        /// A UF2 file (default: the IasisOS bundled with this version)
        #[arg(long, value_name = "PATH")]
        file: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub enum ImagesCommand {
    /// List stored images and downloads (the default)
    List {
        /// Print JSON in the agent's own format
        #[arg(long)]
        json: bool,
    },
    /// Show an image's details
    Show {
        /// The image ID, or enough of its start to identify it
        id: String,
        /// Print JSON in the agent's own format
        #[arg(long)]
        json: bool,
    },
    /// List the releases Apple signs for a model, newest first
    Releases {
        /// A model identifier, such as iPad13,18
        model: String,
        /// Print JSON in the agent's own format
        #[arg(long)]
        json: bool,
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
        /// The image ID or a unique prefix
        id: String,
    },
    /// Retry a failed download
    Retry {
        /// The image ID or a unique prefix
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
    /// Share this computer's internet connection with devices on the hubs
    #[arg(long, value_enum, value_name = "ON|OFF")]
    pub sharing: Option<Switch>,
    #[command(flatten)]
    pub restore: RestoreFlags,
    /// Print JSON in the agent's own format
    #[arg(long)]
    pub json: bool,
}

#[derive(Subcommand)]
pub enum SupervisionCommand {
    /// Create an identity when this computer has none
    Create,
    /// Save the certificate for an enrollment profile, in DER format
    Certificate { file: PathBuf },
    /// Back up the certificate and private key in a password-protected PKCS #12 file
    Export { file: PathBuf },
    /// Replace the identity with one from a PKCS #12 file
    Import { file: PathBuf },
}

#[derive(Args)]
pub struct Diagnostics {
    #[command(flatten)]
    pub hub: HubArg,
    /// Refresh every second
    #[arg(long)]
    pub watch: bool,
    /// Print JSON in the agent's own format
    #[arg(long)]
    pub json: bool,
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

pub fn parse_port(value: &str) -> Result<Port, String> {
    value
        .parse::<u8>()
        .ok()
        .and_then(|number| Port::try_from(number).ok())
        .ok_or_else(|| "ports are numbered 1 to 5".into())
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
        let Some(Command::Port(PortCommand::Power { state, act })) =
            parse("port power off 2,4 --hub 80000000a515000f")
                .unwrap()
                .command
        else {
            panic!("port power");
        };
        assert!(!state.on());
        assert_eq!(ports(&act), [2, 4]);
        assert_eq!(act.hub.hub.as_deref(), Some("80000000a515000f"));
    }

    #[test]
    fn charging_takes_one_explicit_preference() {
        for args in ["1 --priority 30", "1,2 --limit 10", "1 --auto"] {
            assert!(parse(&format!("port charge {args}")).is_ok(), "{args}");
        }
        for args in [
            "1",
            "1 --priority 4",
            "1 --limit 61",
            "1 --auto --priority 10",
            "1 --priority 20 --limit 10",
        ] {
            assert!(parse(&format!("port charge {args}")).is_err(), "{args}");
        }
    }

    #[test]
    fn an_action_needs_its_ports_but_a_read_does_not() {
        for line in [
            "restore",
            "revive",
            "advance-setup",
            "dfu",
            "reboot",
            "port power on",
            "port reconnect",
            "port charge --auto",
        ] {
            assert!(parse(line).is_err(), "{line}");
        }
        for line in ["", "status", "port show", "jobs", "hub list", "images"] {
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
