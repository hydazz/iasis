//! Wire examples shared by Rust and Swift contract tests. Set `IASIS_FIXTURES=write` to
//! regenerate them.

use std::{env, fs, path::Path};

use iasis_protocol::{
    AppleMode, CommandResult, DebugActions, HostSession, Hue, Light, Orientation, Port, PortState,
    RestorePhase, Status,
};
use serde::Serialize;

use super::*;

const PKCS12: &str = "MIIJ4QIBAzCCCZcGCSqGSIb3DQEHAaCCCYgEggmEMIIJgDCCBDcGCSqGSIb3DQEH";

fn step(kind: StepKind, state: StepState) -> OperationStep {
    OperationStep {
        kind,
        state,
        erase: None,
        language: (kind == StepKind::SetRegion).then(|| SetupLanguage {
            language: "en-AU".into(),
            locale: "en_AU".into(),
        }),
        system: None,
        progress: None,
        estimated_completion_at: None,
        error: None,
    }
}
fn run(steps: Vec<OperationStep>) -> OperationRun {
    OperationRun {
        ecid: Some("00100000a5150007".into()),
        steps,
    }
}

fn port(number: u8) -> PortView {
    PortView {
        number,
        generation: 7,
        occupied: true,
        device: Some("MacBook Air (M1, 2020)".into()),
        model: Some("MacBookAir10,1".into()),
        serial: Some("TESTDEVICE23".into()),
        system: None,
        ecid: Some("00100000a5150007".into()),
        usb: Some(Usb::Apple),
        mode: Some(AppleMode::Dfu),
        light: Light {
            hue: Hue::Green,
            pulse: false,
            dim: false,
        },
        hint: None,
        link: Some(UsbLink::Usb2),
        power: Some(PortPower {
            source: PowerSource::Pd,
            millivolts: 20_000,
            milliamps: 3_250,
        }),
        allocated_mw: 68_250,
        fault: None,
        advance_setup: None,
        dfu: false,
        reboot: true,
        restore: true,
        enabled: true,
        job: None,
        awaiting: None,
        run: None,
        needs: None,
    }
}

fn state() -> State {
    let working = PortView {
        hint: Some(Hint::WaitingForImage),
        job: Some(Job {
            operation: Operation::Restore,
            phase: RestorePhase::Running,
        }),
        run: Some(run(vec![
            OperationStep {
                system: Some(SystemVersion {
                    os: "iPadOS".into(),
                    version: "26.2".into(),
                    build: "24C101".into(),
                }),
                estimated_completion_at: chrono::DateTime::from_timestamp_secs(1_800_000_000),
                progress: Some(Progress {
                    name: "Restoring the system".into(),
                    percent: 42,
                }),
                ..step(StepKind::Restore, StepState::Active)
            },
            step(StepKind::SetRegion, StepState::Pending),
            step(StepKind::Activate, StepState::Pending),
            step(StepKind::RequestEnrollment, StepState::Pending),
        ])),
        awaiting: Some("iPad_Fall_2022_26.2_24C101_Restore.ipsw".into()),
        light: Light {
            hue: Hue::Purple,
            pulse: true,
            dim: true,
        },
        ..port(1)
    };
    let modes = [
        AppleMode::PortDfu,
        AppleMode::Recovery,
        AppleMode::Kis,
        AppleMode::KisDfu,
        AppleMode::Restore,
    ];
    let hints = [
        Hint::EnteringDfu,
        Hint::WaitingForPower,
        Hint::Unlock,
        Hint::NotDfuPort,
        Hint::ContinueOnDevice,
    ];
    let ports = vec![
        working,
        PortView {
            usb: Some(Usb::Other),
            mode: None,
            device: Some("USB Keyboard".into()),
            ecid: None,
            model: None,
            serial: None,
            hint: Some(Hint::DfuNotConfirmed),
            link: Some(UsbLink::Usb3),
            power: Some(PortPower {
                source: PowerSource::Usb,
                millivolts: 5_000,
                milliamps: 500,
            }),
            job: Some(Job {
                operation: Operation::Revive,
                phase: RestorePhase::Preparing,
            }),
            light: Light {
                hue: Hue::Amber,
                pulse: false,
                dim: false,
            },
            run: Some(run(vec![OperationStep {
                error: Some("The device disconnected".into()),
                ..step(StepKind::Revive, StepState::Unconfirmed)
            }])),
            ..port(2)
        },
        PortView {
            usb: Some(Usb::Ambiguous),
            mode: None,
            hint: Some(Hint::Restarting),
            link: Some(UsbLink::Usb),
            fault: Some("Overcurrent".into()),
            job: Some(Job {
                operation: Operation::Restore,
                phase: RestorePhase::Unconfirmed,
            }),
            light: Light {
                hue: Hue::Red,
                pulse: true,
                dim: false,
            },
            ..port(3)
        },
        PortView {
            usb: Some(Usb::Absent),
            mode: Some(AppleMode::Booted),
            system: Some(SystemVersion {
                os: "iPadOS".into(),
                version: "26.2".into(),
                build: "24C101".into(),
            }),
            device: None,
            hint: Some(Hint::Identifying),
            link: None,
            power: None,
            advance_setup: Some(StepKind::SETUP.into()),
            job: Some(Job {
                operation: Operation::Restore,
                phase: RestorePhase::Reported,
            }),
            run: Some(run(vec![
                step(StepKind::SetRegion, StepState::Complete),
                step(StepKind::Activate, StepState::Complete),
                step(StepKind::RequestEnrollment, StepState::Active),
            ])),
            needs: Some("apple-devices".into()),
            light: Light {
                hue: Hue::White,
                pulse: false,
                dim: true,
            },
            ..port(4)
        },
        PortView {
            occupied: false,
            enabled: false,
            device: None,
            ecid: None,
            usb: None,
            mode: None,
            job: Some(Job {
                operation: Operation::Restore,
                phase: RestorePhase::Failed,
            }),
            light: Light {
                hue: Hue::Off,
                pulse: false,
                dim: false,
            },
            ..port(5)
        },
    ];
    let more = modes
        .iter()
        .enumerate()
        .map(|(index, mode)| PortView {
            mode: Some(*mode),
            hint: Some(hints[index]),
            advance_setup: (index == 0).then(Vec::new),
            run: (*mode == AppleMode::Restore).then(|| {
                run(vec![
                    OperationStep {
                        erase: Some(EraseVerdict::Unconfirmed),
                        ..step(StepKind::Restore, StepState::Complete)
                    },
                    step(StepKind::SetRegion, StepState::OnDevice),
                ])
            }),
            light: Light {
                hue: if *mode == AppleMode::Restore {
                    Hue::Purple
                } else {
                    Hue::Green
                },
                pulse: *mode == AppleMode::Restore,
                dim: false,
            },
            ..port(index as u8 + 1)
        })
        .collect();
    State {
        version: "0.2.0".into(),
        hubs: vec![
            HubView {
                serial: "80000000a515000f".into(),
                name: "Bench A".into(),
                session: Some(3),
                firmware: "0.1.0".into(),
                update: Some(FirmwareUpdate {
                    version: "0.2.0".into(),
                    required: false,
                }),
                upstream_mbps: Some(10_000),
                supply: Supply::Brick,
                restore_power_warning: None,
                pool: Some(Pool {
                    budget_mw: 90_000,
                    allocated_mw: 68_250,
                }),
                host: true,
                restores: true,
                brightness: 50,
                ports,
                notice: Some("The hub declined the restore request".into()),
            },
            HubView {
                serial: "a0000000a5150010".into(),
                name: "Bench B".into(),
                session: Some(1),
                firmware: "0.1.0".into(),
                supply: Supply::Host,
                restore_power_warning: Some("The hub has reached its shared USB power limit. Connect a power supply to the hub or disconnect some devices.".into()),
                host: true,
                ports: more,
                notice: None,
                ..HubView::unreadable(String::new(), String::new())
            },
            HubView::unreadable("e0000000a5150014".into(), "Waiting for the agent to connect".into()),
            HubView {
                firmware: "0.1.0".into(),
                update: Some(FirmwareUpdate {
                    version: "0.2.0".into(),
                    required: true,
                }),
                notice: None,
                ..HubView::unreadable("50000000a515000c".into(), String::new())
            },
        ],
        updating_hubs: vec!["30000000a515000b".into()],
        jobs: vec![
            JobRecord {
                id: 1, hub: "80000000a515000f".into(), port: Port::ALL[1],
                device: Some("iPad (10th generation)".into()), serial: Some("TESTDEVICE23".into()),
                run: run(vec![
                step(StepKind::Restore, StepState::Complete),
                OperationStep {
                    error: Some("The device does not support the requested region".into()),
                    ..step(StepKind::SetRegion, StepState::Failed)
                },
                step(StepKind::Activate, StepState::Skipped),
                step(StepKind::RequestEnrollment, StepState::Skipped),
            ]) },
            JobRecord {
                id: 2, hub: "a0000000a5150010".into(), port: Port::ALL[2],
                device: None, serial: None,
                run: run(vec![step(StepKind::Identify, StepState::Active)]),
            },
        ],
        images: Images {
            images: vec![
                Image {
                    id: "26B131-UniversalMac_27.2.1_26B131_Restore.ipsw".into(),
                    os: "macOS".into(),
                    version: "27.2.1".into(),
                    build: "26B131".into(),
                    bytes: 19_000_000_000,
                    models: vec!["MacBook Air (M1, 2020)".into()],
                    ready: true,
                    error: None,
                    path: Some(
                        "/var/cache/iasis/images/26B131-UniversalMac_27.2.1_26B131_Restore.ipsw"
                            .into(),
                    ),
                    in_use: true,
                },
                Image {
                    id: "iPad_Fall_2022_26.2_24C101_Restore.ipsw".into(),
                    os: "iPadOS".into(),
                    version: "26.2".into(),
                    build: "24C101".into(),
                    bytes: 8_000_000_000,
                    models: vec!["iPad (10th generation)".into()],
                    ready: false,
                    error: Some("The image download stopped".into()),
                    path: None,
                    in_use: false,
                },
            ],
            fetch: Some(Fetch {
                id: "iPad_Fall_2022_26.2_24C101_Restore.ipsw".into(),
                version: "26.2".into(),
                build: "24C101".into(),
                bytes: 8_000_000_000,
                done: 1_000_000_000,
            }),
        },
        sharing: Some(Sharing {
            enabled: true,
            problem: Some("No route to the internet".into()),
            ports: vec![SharingPort {
                hub: "80000000a515000f".into(),
                port: 2,
                active: true,
                problem: Some("DHCP failed".into()),
            }],
        }),
        restore_settings: RestoreSettings {
            shutdown_macs: false,
            advance_setup: true,
            setup: setup(),
        },
        supervision: Supervision {
            name: Some("Iasis on bench".into()),
            certificate: Some("MIIBszCCAVmgAwIBAgIIb3Vy".into()),
            problem: Some("supervision.pem contains no supervision certificate".into()),
        },
        missing: vec![
            Prerequisite {
                id: "apple-devices".into(),
                name: "Apple Devices".into(),
                url: Some("https://apps.microsoft.com/detail/9NP83LWLPZ9K".into()),
                reason: "Install Apple Devices and sign in to Windows to restore or revive a running iPhone or iPad."
                    .into(),
            },
            Prerequisite {
                id: "usbmuxd".into(),
                name: "usbmuxd".into(),
                url: None,
                reason: "Restores can't reach devices because usbmuxd isn't responding. Run `sudo systemctl restart usbmuxd`."
                    .into(),
            },
        ],
    }
}

fn selection() -> Selection {
    Selection {
        hub: "80000000a515000f".into(),
        session: 3,
        targets: vec![Target {
            port: Port::ALL[1],
            generation: 7,
            ecid: Some(0x0002_0000_a515_0009),
        }],
    }
}

fn requests() -> Vec<Request> {
    let hub = || "80000000a515000f".to_owned();
    vec![
        Request::State,
        Request::Watch,
        Request::Plan {
            hubs: vec![selection()],
        },
        Request::Restore {
            ecids: vec!["00020000a5150009".into()],
            latest: true,
            options: RestoreOptions::default(),
        },
        Request::Revive {
            hubs: vec![selection()],
            latest: false,
        },
        Request::Dfu {
            hubs: vec![selection()],
        },
        Request::Reboot {
            hubs: vec![selection()],
        },
        Request::AdvanceSetup {
            hubs: vec![selection()],
            setup: SetupChoices::default(),
        },
        Request::Power {
            hub: hub(),
            port: 2,
            on: true,
        },
        Request::DebugUsb {
            hub: hub(),
            port: 1,
            on: true,
        },
        Request::Rename {
            hub: hub(),
            name: "Bench A".into(),
        },
        Request::Brightness {
            hub: hub(),
            percent: 50,
        },
        Request::Update {
            hub: hub(),
            bytes: Some(518_144),
        },
        Request::Sharing { enabled: true },
        Request::RestoreSettings(RestoreOptions {
            advance_setup: Some(true),
            setup: SetupChoices {
                language: Some("en-AU".into()),
                locale: Some("en_AU".into()),
                enroll: None,
            },
            ..RestoreOptions::default()
        }),
        Request::ImportSupervision {
            pkcs12: PKCS12.into(),
            password: "correct horse".into(),
        },
        Request::ExportSupervision {
            password: "correct horse".into(),
        },
        Request::Download {
            model: "MacBookAir10,1".into(),
            build: Some("26B131".into()),
        },
        Request::Releases {
            model: "MacBookAir10,1".into(),
        },
        Request::Import {
            name: "UniversalMac_27.2.1_26B131_Restore.ipsw".into(),
            bytes: 19_000_000_000,
        },
        Request::Remove {
            image: "26B131-UniversalMac_27.2.1_26B131_Restore.ipsw".into(),
        },
        Request::Catalog,
        Request::Diagnostics { hub: hub() },
        Request::Report,
    ]
}

fn setup() -> SetupOptions {
    SetupOptions {
        region: SetupLanguage {
            language: "en-AU".into(),
            locale: "en_AU".into(),
        },
        enroll: true,
    }
}

fn release() -> Release {
    Release {
        os: "macOS".into(),
        version: "27.2.1".into(),
        build: "26B131".into(),
        bytes: 19_000_000_000,
    }
}

fn replies() -> Vec<Reply> {
    vec![
        Reply::Ok,
        Reply::Error("The hub reconnected. Select the devices again.".into()),
        Reply::Catalog(vec![CatalogModel {
            identifier: "MacBookAir10,1".into(),
            name: "MacBook Air (M1, 2020)".into(),
        }]),
        Reply::Releases(vec![release()]),
        Reply::Jobs(vec![1, 2]),
        Reply::Plan(vec![
            Planned {
                ecid: "00020000a5150009".into(),
                hub: "80000000a515000f".into(),
                port: 2,
                offer: Some(Offer {
                    latest: Some(release()),
                    held: Some(Release {
                        version: "27.1".into(),
                        build: "26A100".into(),
                        ..release()
                    }),
                    problem: Some("The image catalog did not respond".into()),
                }),
            },
            Planned {
                ecid: "00100000a5150007".into(),
                hub: "80000000a515000f".into(),
                port: 3,
                offer: None,
            },
        ]),
        Reply::Supervision(PKCS12.into()),
        Reply::Report("Iasis report, 2026-11-30T12:00:00.000Z\n".into()),
    ]
}

fn diagnostics() -> Diagnostics {
    let mut status = Status {
        uptime_ms: 3_600_000,
        revision: 812,
        host: Some(HostSession {
            id: 3,
            restore_ready: true,
            internet_sharing: false,
            restore_remaining_secs: Some(720),
        }),
        bus_mv: Some(24_030),
        thermistor_adc: [Some(2_048), Some(1_990)],
        charging_budget_mw: 90_000,
        ..Status::default()
    };
    let first = &mut status.ports[0];
    first.enabled = true;
    first.generation = 7;
    first.state = PortState::Contract;
    first.orientation = Some(Orientation::Cc1);
    first.vbus_mv = Some(30_037);
    first.vbus_ok = true;
    first.contract_mv = 20_000;
    first.contract_ma = 3_250;
    first.allocated_mw = 68_250;
    first.command_id = 4;
    first.command_generation = first.generation;
    first.debug_usb_mapped = Some(true);
    first.command_result = CommandResult::Acknowledged;
    first.debug_actions = DebugActions::Listed([0x0106, 0x0606, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    first.ecid = Some(0x0010_0000_a515_0007);
    first.hard_resets_sent = 1;
    first.hard_resets_received = 2;
    first.pd_write_retries = 3;
    first.requests_rejected = 4;
    let topology = |chain: &[u8]| Topology {
        bus: "1".into(),
        port_chain: chain.to_vec(),
    };
    let device = |chain: &[u8], speed| UsbDevice {
        topology: topology(chain),
        vendor_id: 0x0bda,
        product_id: 0x8153,
        serial_number: Some("000001".into()),
        product: Some("USB 10/100/1000 LAN".into()),
        speed,
        apple: None,
    };
    let port = |number: u8, superspeed, devices| PortUsb {
        number,
        usb2: topology(&[2, number]),
        superspeed,
        devices,
        assessment: "No CC attachment.".into(),
    };
    Diagnostics {
        status,
        hub: topology(&[2]),
        upstream_mbps: Some(10_000),
        ports: vec![
            PortUsb {
                assessment: "USB DFU (05ac:1227), ECID 00100000a5150007. DFU is already present."
                    .into(),
                ..port(
                    1,
                    Companion::Mapped {
                        topology: topology(&[3, 1]),
                    },
                    vec![UsbDevice {
                        vendor_id: 0x05ac,
                        product_id: 0x1227,
                        serial_number: Some("CPID:8103 ECID:00100000A5150007".into()),
                        product: Some("Apple Mobile Device (DFU Mode)".into()),
                        apple: Some(AppleUsb {
                            mode: AppleMode::Dfu,
                            model: Some("MacBookAir10,1".into()),
                            ecid: Some("00100000a5150007".into()),
                        }),
                        ..device(&[2, 1], Speed::High)
                    }],
                )
            },
            port(
                2,
                Companion::Unavailable,
                vec![UsbDevice {
                    vendor_id: 0x05ac,
                    product_id: 0x1281,
                    apple: Some(AppleUsb {
                        mode: AppleMode::Recovery,
                        model: None,
                        ecid: None,
                    }),
                    ..device(&[2, 2], Speed::SuperPlus)
                }],
            ),
            port(
                3,
                Companion::Ambiguous,
                vec![device(&[2, 3], Speed::Full), device(&[2, 3, 1], Speed::Low)],
            ),
            port(
                4,
                Companion::Unavailable,
                vec![device(&[2, 4], Speed::Super)],
            ),
            port(
                5,
                Companion::Unavailable,
                vec![device(&[2, 5], Speed::Unknown)],
            ),
        ],
    }
}

fn check(name: &str, value: &impl Serialize) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(name);
    let mut text = serde_json::to_string_pretty(value).unwrap();
    text.push('\n');
    if env::var_os("IASIS_FIXTURES").is_some_and(|mode| mode == "write") {
        fs::write(&path, text).unwrap();
    } else {
        assert_eq!(
            fs::read_to_string(&path).unwrap_or_default(),
            text,
            "{} is out of date; run IASIS_FIXTURES=write cargo test -p iasis-api",
            path.display()
        );
    }
}

fn round_trip<T: Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug>(value: &T) {
    let text = serde_json::to_string(value).unwrap();
    assert_eq!(&serde_json::from_str::<T>(&text).unwrap(), value);
}

#[test]
fn every_message_matches_its_fixture() {
    let state = state();
    round_trip(&state);
    check("state.json", &state);
    let requests = requests();
    requests.iter().for_each(round_trip);
    check("requests.json", &requests);
    let replies = replies();
    replies.iter().for_each(round_trip);
    check("replies.json", &replies);
    let diagnostics = Reply::Diagnostics(Box::new(diagnostics()));
    round_trip(&diagnostics);
    check("diagnostics.json", &diagnostics);
}

#[test]
fn a_target_names_its_device_by_ecid() {
    let wire = r#"{"port":1,"generation":7,"ecid":"000000000000002a"}"#;
    let target: Target = serde_json::from_str(wire).unwrap();
    assert_eq!(serde_json::to_string(&target).unwrap(), wire);
    for bad in [
        "0",
        "fffffffffffffffff",
        "0000000000000000",
        "remembered Mac",
    ] {
        assert!(serde_json::from_str::<Target>(&wire.replace("000000000000002a", bad)).is_err());
    }
}

#[test]
fn a_read_only_option_cannot_be_ignored_on_a_device_action() {
    let action = r#"{"op":"advance_setup","hubs":[],"setup":{"language":"en","locale":"en_US"},"check_only":true}"#;
    assert!(serde_json::from_str::<Request>(action).is_err());
}

#[test]
fn a_request_overrides_only_the_settings_it_names() {
    let wire = r#"{"op":"restore","ecids":["00020000a5150009"],"latest":false,"options":{"advance_setup":true,"setup":{"language":"fr-CA"}}}"#;
    let Request::Restore { options, .. } = serde_json::from_str(wire).unwrap() else {
        panic!("expected a restore");
    };
    assert_eq!(options.advance_setup, Some(true));
    assert_eq!(options.shutdown_macs, None);
    assert_eq!(options.setup.language.as_deref(), Some("fr-CA"));
    assert_eq!(options.setup.locale, None);
    let plain = r#"{"op":"restore","ecids":[],"latest":false}"#;
    let request: Request = serde_json::from_str(plain).unwrap();
    assert_eq!(serde_json::to_string(&request).unwrap(), plain);
    let unknown = r#"{"op":"restore_settings","setup":{"region":"AU"}}"#;
    assert!(serde_json::from_str::<Request>(unknown).is_err());
}
