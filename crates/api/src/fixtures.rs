//! Wire examples shared by the agent and desktop clients. Set `IASIS_FIXTURES=write` to
//! regenerate them.

use std::{env, fs, path::Path};

use iasis_protocol::{
    AppleMode, CommandResult, DebugActions, HostSession, Hue, Light, Orientation, Port, PortState,
    Status, Thermistor, ThermistorLocation,
};
use serde::Serialize;

use super::*;

const PKCS12: &str = "MIIJ4QIBAzCCCZcGCSqGSIb3DQEHAaCCCYgEggmEMIIJgDCCBDcGCSqGSIb3DQEH";

fn step(kind: StepKind, state: StepState) -> OperationStep {
    OperationStep {
        kind,
        state,
        installed_at: None,
        erase: None,
        language: (kind == StepKind::SetRegion).then(|| SetupLanguage {
            language: "en-AU".into(),
            locale: "en_AU".into(),
        }),
        system: None,
        prompt: None,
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

fn at(secs: i64) -> DateTime<Utc> {
    DateTime::from_timestamp_secs(secs).unwrap()
}

const fn light(hue: Hue, pulse: bool, dim: bool) -> Light {
    Light { hue, pulse, dim }
}

fn port(number: u8) -> PortView {
    PortView {
        number: Port::ALL[usize::from(number) - 1],
        label: Some("Meters".into()),
        generation: 7,
        enabled: true,
        feed: Supply::External,
        switchable: true,
        power_cycle: true,
        power_policy: PowerPolicy::Automatic,
        occupied: true,
        status: PortStatus::Dfu,
        device: Some("MacBook Air (M1, 2020)".into()),
        kind: Some(DeviceKind::MacBook),
        downstream_hub: None,
        usb_device: None,
        connected_devices: vec![],
        pd_partner: None,
        orientation: None,
        cable: None,
        measured_ua: None,
        model: Some("MacBookAir10,1".into()),
        serial: Some("TESTDEVICE23".into()),
        system: None,
        ecid: Some("00100000a5150007".into()),
        usb: Some(Usb::Apple),
        mode: Some(DeviceMode::Dfu),
        light: light(Hue::Green, false, false),
        link: Some(UsbLink::Usb2),
        link_mbps: Some(480),
        debug_usb: false,
        power: Some(PortPower {
            agreement: PowerAgreement::Pd,
            millivolts: 20_000,
            milliamps: 3_250,
        }),
        reserved_mw: 66_690,
        measured_mw: None,
        fault: None,
        dfu: None,
        advance_setup: None,
        restart: true,
        restore: true,
        job: None,
        awaiting: None,
        operations: vec![],
        hint: None,
        needs: None,
        display: PortDisplay::default(),
    }
}

fn usb(vendor: Option<&str>, vendor_id: u16, product: &str) -> UsbIdentity {
    UsbIdentity {
        vendor: vendor.map(str::to_owned),
        vendor_id,
        product_id: 0x0411,
        product: Some(product.into()),
    }
}

/// Job 3, on hub A's first port.
fn restoring() -> Vec<OperationStep> {
    vec![
        OperationStep {
            system: Some(SystemVersion {
                os: "iPadOS".into(),
                version: "26.2".into(),
                build: "24C101".into(),
            }),
            estimated_completion_at: Some(at(1_800_000_000)),
            progress: Some(Progress {
                name: "Uploading image".into(),
                percent: 42,
            }),
            ..step(StepKind::Restore, StepState::Active)
        },
        step(StepKind::CheckSetup, StepState::Pending),
        step(StepKind::SetRegion, StepState::Pending),
        step(StepKind::Activate, StepState::Pending),
        step(StepKind::RequestEnrollment, StepState::Pending),
    ]
}

/// Hub A combines facts that can hold at once. The other hubs show one port per status.
pub(crate) fn state() -> State {
    let mut bench_a = vec![
        PortView {
            status: PortStatus::Working {
                kind: JobKind::Restore,
                percent: Some(42),
                finish_at: Some(at(1_800_000_000)),
            },
            device: Some("iPad (10th generation)".into()),
            kind: Some(DeviceKind::IPad),
            model: Some("iPad13,18".into()),
            mode: Some(DeviceMode::Restore),
            job: Some(3),
            switchable: false,
            power_cycle: false,
            operations: run(restoring()).operations(),
            power: Some(PortPower {
                agreement: PowerAgreement::Pd,
                millivolts: 15_000,
                milliamps: 3_000,
            }),
            reserved_mw: 46_440,
            measured_ua: Some(1_176_400),
            measured_mw: Some(17_640),
            light: light(Hue::Purple, true, true),
            ..port(1)
        },
        PortView {
            status: PortStatus::Idle,
            usb: Some(Usb::Other),
            mode: None,
            device: Some("USB Hub".into()),
            pd_partner: Some(UsbIdentity {
                vendor: Some("Lenovo".into()),
                vendor_id: 0x17ef,
                product_id: 0xa513,
                product: None,
            }),
            orientation: Some("CC2".into()),
            cable: Some(Cable {
                active: false,
                supported: true,
                milliamps: Some(5000),
                usb: Some("10 Gb/s (Gen 2)".into()),
            }),
            kind: Some(DeviceKind::UsbHub),
            usb_device: Some(usb(Some("Realtek Semiconductor Corp."), 0x0bda, "USB Hub")),
            connected_devices: vec![
                usb(None, 0x1234, "USB Keyboard"),
                usb(None, 0x1234, "USB Mouse"),
            ],
            ecid: None,
            model: None,
            serial: None,
            link: Some(UsbLink::Usb3),
            link_mbps: Some(5000),
            power: Some(PortPower {
                agreement: PowerAgreement::TypeC,
                millivolts: 5_000,
                milliamps: 1_500,
            }),
            reserved_mw: 8_010,
            measured_ua: Some(24_300),
            measured_mw: Some(120),
            power_policy: PowerPolicy::Limit(10),
            restart: false,
            restore: false,
            light: light(Hue::White, false, true),
            ..port(2)
        },
        PortView {
            status: PortStatus::Fault,
            power_cycle: false,
            serial: Some("TESTDEVICE03".into()),
            ecid: Some("00100000a5150003".into()),
            usb: Some(Usb::Ambiguous),
            mode: None,
            link: Some(UsbLink::Usb),
            link_mbps: None,
            power: None,
            reserved_mw: 0,
            restart: false,
            restore: false,
            fault: Some("Overcurrent".into()),
            light: light(Hue::Red, true, false),
            ..port(3)
        },
        PortView {
            status: PortStatus::WaitingForUsb,
            usb: Some(Usb::Absent),
            mode: None,
            device: Some("Apple Device".into()),
            kind: None,
            model: None,
            serial: None,
            ecid: None,
            link: None,
            link_mbps: None,
            power: Some(PortPower {
                agreement: PowerAgreement::Pd,
                millivolts: 9_000,
                milliamps: 3_000,
            }),
            reserved_mw: 28_440,
            measured_ua: Some(2_741_200),
            measured_mw: Some(24_810),
            power_policy: PowerPolicy::Priority(30),
            needs: Some("apple-devices".into()),
            light: light(Hue::White, false, true),
            ..port(4)
        },
        PortView {
            status: PortStatus::Off,
            power_cycle: false,
            fault: Some("Overcurrent".into()),
            enabled: false,
            occupied: false,
            device: None,
            kind: None,
            model: None,
            serial: None,
            ecid: None,
            usb: None,
            mode: None,
            link: None,
            link_mbps: None,
            power: None,
            reserved_mw: 0,
            restart: false,
            restore: false,
            light: light(Hue::Off, false, false),
            measured_ua: Some(0),
            measured_mw: Some(0),
            ..port(5)
        },
    ];
    use DeviceKind as K;
    let one_each = [
        (
            PortStatus::WaitingForImage,
            Some(K::MacMini),
            "Mac mini (2024)",
        ),
        (
            PortStatus::Restarting,
            Some(K::MacStudio),
            "Mac Studio (2025)",
        ),
        (PortStatus::EnteringDfu, Some(K::MacPro), "Mac Pro (2023)"),
        (
            PortStatus::DfuUnconfirmed,
            Some(K::IMac),
            "iMac (24-inch, 2024)",
        ),
        (
            PortStatus::Finished {
                kind: JobKind::AdvanceSetup,
            },
            Some(K::IPod),
            "iPod touch (7th generation)",
        ),
        (PortStatus::Empty, None, ""),
        (
            PortStatus::WaitingForPower,
            Some(K::HomePodMini),
            "HomePod mini",
        ),
        (PortStatus::NotDfuPort, Some(K::Mac), "Mac"),
        // Only Debug USB has appeared after the identification window.
        (PortStatus::WaitingForDevice, None, "Apple Device"),
        (
            PortStatus::Recovery,
            Some(K::AppleWatch),
            "Apple Watch Series 11",
        ),
        (PortStatus::Idle, Some(K::AppleVision), "Apple Vision Pro"),
        (
            PortStatus::Supplying {
                voltage: SupplyVoltage::Below,
            },
            None,
            "",
        ),
        (
            PortStatus::Idle,
            Some(K::HomePod),
            "HomePod (2nd generation)",
        ),
        (
            PortStatus::Idle,
            Some(K::AppleTv),
            "Apple TV 4K (3rd generation)",
        ),
        (PortStatus::Idle, Some(K::Iasis), "Bench B"),
    ];
    let mode = |status| match status {
        PortStatus::Recovery => Some(DeviceMode::Recovery),
        PortStatus::Idle | PortStatus::Finished { .. } => Some(DeviceMode::Booted),
        PortStatus::Dfu => Some(DeviceMode::Dfu),
        PortStatus::Restarting => Some(DeviceMode::Restore),
        PortStatus::NotDfuPort | PortStatus::WaitingForDevice | PortStatus::Empty => None,
        _ => Some(DeviceMode::PortDfu),
    };
    // The Mac answers only through Debug USB, in DFU or not.
    let debug_usb = |status| {
        matches!(
            status,
            PortStatus::Dfu | PortStatus::NotDfuPort | PortStatus::WaitingForDevice
        )
    };
    let mut ports = one_each.map(|(status, kind, device)| {
        let empty = status == PortStatus::Empty;
        let named = !device.is_empty();
        let switchable = !matches!(
            status,
            PortStatus::Restarting | PortStatus::WaitingForImage | PortStatus::EnteringDfu
        );
        PortView {
            status,
            feed: if empty || status == PortStatus::WaitingForPower {
                Supply::Off
            } else {
                Supply::Host
            },
            switchable,
            power_cycle: switchable && !empty && status != PortStatus::WaitingForPower,
            occupied: !empty,
            device: named.then(|| device.into()),
            model: None,
            serial: None,
            ecid: None,
            restore: named,
            restart: named,
            usb: (!empty).then_some(Usb::Apple),
            link: (!empty).then_some(UsbLink::Usb2),
            link_mbps: (!empty).then_some(480),
            power: None,
            reserved_mw: 0,
            kind,
            mode: mode(status),
            debug_usb: debug_usb(status),
            awaiting: (status == PortStatus::WaitingForImage)
                .then(|| "UniversalMac_27.2.1_26B131_Restore.ipsw".into()),
            advance_setup: (status == PortStatus::Idle).then_some(SetupAction::Complete),
            operations: if matches!(status, PortStatus::Finished { .. }) {
                run(vec![
                    step(StepKind::Restore, StepState::Complete),
                    step(StepKind::CheckSetup, StepState::Complete),
                    OperationStep {
                        error: Some("Invalid Profile (MCProfileErrorDomain 1000)".into()),
                        ..step(StepKind::RequestEnrollment, StepState::Failed)
                    },
                ])
                .operations()
            } else {
                Vec::new()
            },
            light: light(Hue::Purple, true, false),
            ..port(1)
        }
    });
    for row in &mut bench_a {
        if row.power.is_none() {
            row.feed = Supply::Off;
        }
        row.hint = row.connection_hint(Supply::External);
    }
    for row in &mut ports {
        row.hint = row.connection_hint(Supply::Host);
    }
    // A bench supply with a low voltage reading.
    ports[11] = PortView {
        feed: Supply::External,
        usb: None,
        mode: None,
        link: None,
        link_mbps: None,
        power: Some(PortPower {
            agreement: PowerAgreement::Supply,
            millivolts: 12_000,
            milliamps: 1_500,
        }),
        reserved_mw: 18_360,
        power_policy: PowerPolicy::Supply(Setpoint {
            millivolts: 12_000,
            milliamps: 1_500,
        }),
        power_cycle: false,
        light: light(Hue::Cyan, false, false),
        ..ports[11].clone()
    };
    // Bench B, wired to this hub by its host port.
    ports[14] = PortView {
        usb: Some(Usb::Other),
        mode: None,
        serial: Some("A0000000A5150010".into()),
        downstream_hub: Some("A0000000A5150010".into()),
        switchable: false,
        power_cycle: false,
        link: Some(UsbLink::Usb3),
        link_mbps: Some(10_000),
        restart: false,
        restore: false,
        advance_setup: None,
        light: light(Hue::White, false, false),
        ..ports[14].clone()
    };
    let hub = |serial: &str, name: &str, title: &str, ports: &mut [PortView]| {
        for (port, number) in ports.iter_mut().zip(Port::ALL) {
            port.number = number;
        }
        HubView {
            name: name.into(),
            title: title.into(),
            session: Some(1),
            hardware: Some("1.0.0".into()),
            firmware: "0.1.0".into(),
            supply: Supply::Host,
            host_allowance_ma: Some(3000),
            host_limit_ma: Some(1890),
            host: true,
            ports: ports.to_vec(),
            notice: None,
            ..HubView::unreadable(serial.into(), String::new())
        }
    };
    let (b, rest) = ports.split_at_mut(5);
    let (c, d) = rest.split_at_mut(5);
    b[0].measured_ua = Some(130_100);
    b[0].measured_mw = Some(650);
    let bench_b = HubView {
        hardware: Some("1.1.0".into()),
        has_power_monitors: true,
        measured_output_mw: Some(650),
        shortage: Some(Shortage::Limit),
        ..hub("A0000000A5150010", "Bench B", "Bench B", b)
    };
    // A port waits for power while the others share the host limit.
    let bench_c = HubView {
        shortage: Some(Shortage::Limit),
        ..hub("A0000000A5150011", "Bench", "Bench · 0011", c)
    };
    let bench_d = HubView {
        supply: Supply::External,
        ..hub("A0000000A5150012", "Bench", "Bench · 0012", d)
    };
    let current: Vec<_> = bench_a.iter().map(|port| port.power_policy).collect();
    let mut supplies = [PowerPolicy::Automatic; 5];
    supplies[2] = PowerPolicy::Supply(Setpoint {
        millivolts: 12_000,
        milliamps: 2000,
    });
    supplies[3] = supplies[2];
    supplies[4] = PowerPolicy::Limit(15);
    let mut state = State {
        version: "0.2.0".into(),
        hubs: vec![
            HubView {
                serial: "80000000A515000F".into(),
                name: "Bench A".into(),
                title: "Bench A".into(),
                session: Some(3),
                hardware: Some("1.1.0".into()),
                firmware: "0.1.0".into(),
                update: Some(FirmwareUpdate {
                    version: "0.2.0".into(),
                    required: false,
                }),
                upstream_mbps: Some(10_000),
                supply: Supply::External,
                supply_profiles: [(5000, 3000), (9000, 3000), (15_000, 3000), (20_000, 5000)]
                    .map(|(millivolts, milliamps)| SupplyProfile {
                        millivolts,
                        milliamps,
                    })
                    .to_vec(),
                supply_profile: Some(SupplyProfile {
                    millivolts: 20_000,
                    milliamps: 5000,
                }),
                host_allowance_ma: Some(3000),
                host_limit_ma: None,
                measured_input_mw: Some(56_782),
                measured_output_mw: Some(42_570),
                shortage: None,
                has_power_monitors: true,
                pool: Some(Pool {
                    budget_mw: 90_000,
                    reserved_mw: bench_a.iter().map(|port| port.reserved_mw).sum(),
                }),
                host: true,
                restores: true,
                brightness: 50,
                presets: vec![
                    Preset::new("Charging", &[PowerPolicy::Automatic; 5], false, &current),
                    Preset::new("Restore", &current, true, &current),
                    Preset::new("Meters", &supplies, false, &current),
                ],
                presets_full: false,
                ports: bench_a,
                notice: Some("The hub declined the restore request.".into()),
                display: HubDisplay::default(),
            },
            bench_b,
            bench_c,
            bench_d,
            HubView {
                title: "Iasis".into(),
                ..HubView::unreadable("E0000000A5150014".into(), "Waiting for the agent to connect.".into())
            },
            HubView {
                title: "Iasis".into(),
                hardware: Some("1.0.0".into()),
                firmware: "0.1.0".into(),
                update: Some(FirmwareUpdate {
                    version: "0.2.0".into(),
                    required: true,
                }),
                notice: None,
                ..HubView::unreadable("50000000A515000C".into(), String::new())
            },
        ],
        updating_hubs: vec!["30000000A515000B".into()],
        jobs: jobs(),
        images: Images {
            error: None,
            images: vec![
                Image {
                    id: "233e85a09887579d47d0b195e7db72be7f204261059c6946f719acf6b300814f".into(),
                    os: "macOS".into(),
                    version: "27.2.1".into(),
                    build: "26B131".into(),
                    bytes: 19_000_000_000,
                    summary: None,
                    models: vec![macbook_air()],
                    ready: true,
                    error: None,
                    path: Some(
                        "/var/cache/iasis/images/UniversalMac_27.2.1_26B131_Restore.ipsw"
                            .into(),
                    ),
                    in_use: true,
                },
                Image {
                    id: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
                    os: "iPadOS".into(),
                    version: "26.2".into(),
                    build: "24C101".into(),
                    bytes: 8_000_000_000,
                    summary: None,
                    models: vec![],
                    ready: false,
                    error: None,
                    path: None,
                    in_use: false,
                },
            ],
            fetch: Some(Fetch {
                id: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
                version: "26.2".into(),
                build: "24C101".into(),
                bytes: 8_000_000_000,
                done: 1_000_000_000,
                estimated_completion_at: Some(at(1_800_000_600)),
            }),
        },
        sharing: Some(Sharing {
            enabled: true,
            ready: false,
            problem: Some("No route to the internet".into()),
            ports: vec![SharingPort {
                hub: "A0000000A5150010".into(),
                port: Port::ALL[4],
                active: true,
                problem: Some("DHCP failed".into()),
            }],
        }),
        restore_settings: RestoreSettings {
            shutdown_macs: false,
            advance_setup: true,
            setup: setup(),
        },
        confirmations: Confirmations::new(|hazard| hazard == Hazard::BootPreset),
        supervision: Supervision {
            name: Some("Iasis on bench".into()),
            certificate: Some("MIIBszCCAVmgAwIBAgIIb3Vy".into()),
            fingerprint: Some("3F:2A:9C:00:5B:E1:47:D8:6C:21:A0:9E:44:B7:13:C5:8D:F2:06:7A:19:E4:BB:30:52:C8:0D:6F:A1:93:27:E5".into()),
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
        ],
        overall: Overall::Attention,
    };
    display::fill(&mut state);
    state
}

/// Jobs with installation, setup and device evidence in different combinations.
fn jobs() -> Vec<JobRecord> {
    let job = |id, kind, port: usize, steps| {
        let run = run(steps);
        JobRecord {
            id,
            can_cancel: false,
            kind,
            hub: "80000000A515000F".into(),
            port: Port::ALL[port - 1],
            device: Some("iPad (10th generation)".into()),
            serial: Some("TESTDEVICE23".into()),
            device_kind: Some(DeviceKind::IPad),
            started_at: at(1_799_990_000 + id as i64 * 60),
            finished_at: run.finished().then(|| at(1_799_991_500 + id as i64 * 60)),
            operations: run.operations(),
            run,
        }
    };
    let profile = || OperationStep {
        error: Some("Invalid Profile (MCProfileErrorDomain 1000)".into()),
        ..step(StepKind::RequestEnrollment, StepState::Failed)
    };
    let installed = || OperationStep {
        installed_at: Some(at(1_799_991_000)),
        erase: Some(EraseVerdict::Confirmed {
            evidence: "The device reported its erase checkpoint".into(),
        }),
        ..step(StepKind::Restore, StepState::Complete)
    };
    let checked = || step(StepKind::CheckSetup, StepState::Complete);
    let skipped = || step(StepKind::SetRegion, StepState::Skipped);
    let activated = || step(StepKind::Activate, StepState::Complete);
    vec![
        job(
            1,
            JobKind::Restore,
            2,
            vec![
                installed(),
                checked(),
                OperationStep {
                    error: Some("The device does not support the requested region".into()),
                    ..step(StepKind::SetRegion, StepState::Failed)
                },
                step(StepKind::Activate, StepState::Skipped),
                step(StepKind::RequestEnrollment, StepState::Skipped),
            ],
        ),
        job(
            2,
            JobKind::AdvanceSetup,
            3,
            vec![
                step(StepKind::CheckSetup, StepState::Complete),
                step(StepKind::SetRegion, StepState::Complete),
                step(StepKind::Activate, StepState::Complete),
                step(StepKind::RequestEnrollment, StepState::Skipped),
            ],
        ),
        job(3, JobKind::Restore, 1, restoring()),
        job(
            4,
            JobKind::Revive,
            2,
            vec![OperationStep {
                error: Some("The device disconnected".into()),
                ..step(StepKind::Revive, StepState::Failed)
            }],
        ),
        JobRecord {
            device: None,
            serial: None,
            device_kind: None,
            ..job(
                5,
                JobKind::Restore,
                4,
                vec![OperationStep {
                    erase: Some(EraseVerdict::Failed {
                        evidence: "The data volume still holds user files".into(),
                    }),
                    ..step(StepKind::Restore, StepState::Complete)
                }],
            )
        },
        job(
            6,
            JobKind::Restore,
            1,
            vec![installed(), checked(), skipped(), activated()],
        ),
        job(
            7,
            JobKind::AdvanceSetup,
            2,
            vec![
                checked(),
                skipped(),
                step(StepKind::Activate, StepState::Skipped),
                profile(),
            ],
        ),
        job(
            8,
            JobKind::Restore,
            3,
            vec![
                OperationStep {
                    erase: Some(EraseVerdict::Unconfirmed),
                    ..installed()
                },
                checked(),
                skipped(),
                activated(),
                profile(),
            ],
        ),
        job(
            9,
            JobKind::AdvanceSetup,
            4,
            vec![
                checked(),
                skipped(),
                step(StepKind::Activate, StepState::Skipped),
            ],
        ),
        job(
            10,
            JobKind::Revive,
            5,
            vec![OperationStep {
                error: Some("Check the device before trying again.".into()),
                ..step(StepKind::Revive, StepState::Unconfirmed)
            }],
        ),
        job(
            11,
            JobKind::Restore,
            2,
            vec![installed(), checked(), skipped(), activated(), profile()],
        ),
    ]
}

fn selection() -> Selection {
    Selection {
        hub: "80000000A515000F".into(),
        session: 3,
        targets: vec![Target {
            port: Port::ALL[1],
            generation: 7,
            ecid: Some(0x0002_0000_a515_0009),
        }],
    }
}

fn requests() -> Vec<Request> {
    let hub = || "80000000A515000F".to_owned();
    vec![
        Request::State,
        Request::Watch,
        Request::Plan {
            operation: Operation::Restore,
            hubs: vec![selection()],
            options: RestoreOptions::default(),
        },
        Request::Restore {
            devices: vec![
                Confirmed {
                    ecid: "00020000a5150009".into(),
                    build: Some("26B131".into()),
                },
                Confirmed {
                    ecid: "00100000a5150007".into(),
                    build: None,
                },
            ],
            latest: true,
            options: planned_options(),
        },
        Request::Revive {
            hubs: vec![selection()],
            latest: false,
        },
        Request::Dfu {
            hubs: vec![selection()],
        },
        Request::Restart {
            hubs: vec![selection()],
        },
        Request::AdvanceSetup {
            hubs: vec![selection()],
            setup: SetupChoices::default(),
        },
        Request::Power {
            hub: hub(),
            port: Port::ALL[1],
            on: true,
            supply: Some(Setpoint {
                millivolts: 9000,
                milliamps: 1500,
            }),
        },
        Request::SetPowerPolicy {
            hub: hub(),
            ports: vec![Port::ALL[1], Port::ALL[2]],
            policy: PowerPolicy::Limit(10),
        },
        Request::SetPowerPolicy {
            hub: hub(),
            ports: vec![Port::ALL[1]],
            policy: PowerPolicy::Supply(Setpoint {
                millivolts: 12_000,
                milliamps: 1_500,
            }),
        },
        Request::SetPortLabel {
            hub: hub(),
            port: Port::ALL[1],
            label: "Meters".into(),
        },
        Request::PowerCycle {
            hubs: vec![selection()],
        },
        Request::DebugUsb {
            hub: hub(),
            port: Port::ALL[0],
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
        Request::SavePreset {
            hub: hub(),
            name: "Meters".into(),
        },
        Request::RenamePreset {
            hub: hub(),
            name: "Meters".into(),
            to: "Bench".into(),
        },
        Request::ApplyPreset {
            hub: hub(),
            name: "Meters".into(),
        },
        Request::RemovePreset {
            hub: hub(),
            name: "Meters".into(),
        },
        Request::SetBootPreset {
            hub: hub(),
            name: Some("Meters".into()),
        },
        Request::SetBootPreset {
            hub: hub(),
            name: None,
        },
        Request::Sharing { enabled: true },
        Request::SetConfirmation {
            hazard: Hazard::PowerSupply,
            ask: false,
        },
        Request::RestoreSettings(RestoreOptions {
            advance_setup: Some(true),
            setup: SetupChoices {
                language: Some("en-AU".into()),
                locale: Some("en_AU".into()),
                enroll: None,
            },
            ..RestoreOptions::default()
        }),
        Request::CreateSupervision,
        Request::CheckSupervisionAccess,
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
        Request::CancelDownload {
            image: "b".repeat(64),
        },
        Request::RetryDownload {
            image: "c".repeat(64),
        },
        Request::Remove {
            image: "233e85a09887579d47d0b195e7db72be7f204261059c6946f719acf6b300814f".into(),
        },
        Request::Catalog,
        Request::Diagnostics { hub: hub() },
        Request::Timeline {
            hub: hub(),
            port: Port::ALL[0],
        },
        Request::Report,
        Request::CancelJob { id: 7 },
    ]
}

fn planned_options() -> RestoreOptions {
    RestoreOptions {
        shutdown_macs: Some(false),
        advance_setup: Some(true),
        setup: SetupChoices {
            language: Some("en-AU".into()),
            locale: Some("en_AU".into()),
            enroll: Some(true),
        },
    }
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
        image: Some(state().images.images[0].id.clone()),
        os: "macOS".into(),
        version: "27.2.1".into(),
        build: "26B131".into(),
        bytes: 19_000_000_000,
    }
}

fn macbook_air() -> CatalogModel {
    CatalogModel {
        ambiguous: false,
        kind: Some(DeviceKind::MacBook),
        identifier: "MacBookAir10,1".into(),
        name: "MacBook Air (M1, 2020)".into(),
    }
}

fn replies() -> Vec<Reply> {
    vec![
        Reply::Ok,
        Reply::FirmwareCurrent,
        Reply::Error("The hub reconnected. Select the devices again.".into()),
        Reply::Catalog(vec![macbook_air()]),
        Reply::Releases(vec![release()]),
        Reply::Jobs(vec![1, 2]),
        Reply::Plan(RestorePlan::new(
            vec![
                Planned {
                    ecid: "00020000a5150009".into(),
                    hub: "80000000A515000F".into(),
                    port: Port::ALL[1],
                    device: Some("MacBook Air (13-inch, M5)".into()),
                    offer: Some(Offer {
                        latest: Some(release()),
                        held: Some(Release {
                            image: Some("a".repeat(64)),
                            version: "27.1".into(),
                            build: "26A100".into(),
                            ..release()
                        }),
                        problem: Some("The image catalog did not respond".into()),
                    }),
                },
                Planned {
                    ecid: "00100000a5150007".into(),
                    hub: "80000000A515000F".into(),
                    port: Port::ALL[2],
                    device: None,
                    offer: None,
                },
            ],
            planned_options(),
        )),
        Reply::Submission(Submission {
            jobs: [("00020000a5150009".into(), 1)].into(),
            skipped: [(
                "00100000a5150007".into(),
                "The device is no longer available.".into(),
            )]
            .into(),
        }),
        Reply::Supervision(PKCS12.into()),
        Reply::Preparing("Tap Trust.".into()),
        Reply::Prepared(vec![selection()]),
        Reply::Report("Iasis report, 2026-11-30T12:00:00.000Z\n".into()),
        Reply::Timeline(Timeline {
            average_mv: Some(9981),
            samples: vec![
                TimelineSample {
                    ms: 1_800_000_012_345,
                    current: Some(crate::CurrentSample {
                        ms: 1_800_000_012_341,
                        ua: Some(760_400),
                    }),
                    mv: Some(5078),
                    events: vec![],
                },
                TimelineSample {
                    ms: 1_800_000_012_355,
                    current: None,
                    mv: Some(14_884),
                    events: vec![
                        TimelineEvent {
                            label: "15 V 3 A contract".into(),
                            contract_mv: Some(15_000),
                            fault: false,
                            observed: false,
                        },
                        TimelineEvent {
                            label: "USB 2 enumerated".into(),
                            contract_mv: None,
                            fault: false,
                            observed: true,
                        },
                    ],
                },
                TimelineSample {
                    ms: 1_800_000_012_356,
                    mv: None,
                    events: vec![],
                    current: None,
                },
            ],
        }),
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
        thermistors: [
            Thermistor {
                location: ThermistorLocation::Ports1And2Switches,
                mc: Some(25_000),
            },
            Thermistor {
                location: ThermistorLocation::CoreRegulator,
                mc: None,
            },
        ],
        rp_die_mc: Some(34_200),
        power_monitors: Some(iasis_protocol::PowerMonitors {
            brick_input_ua: Some(2_825_300),
            brick_input_mv: Some(24_100),
            host_input_ua: Some(-3_100),
            host_input_mv: Some(5_012),
            brick_logic_ua: Some(440_200),
            side_power_ua: None,
            brick_die_mc: Some(38_125),
            host_die_mc: Some(31_500),
        }),
        power_budget_mw: 90_000,
        ..Status::default()
    };
    let first = &mut status.ports[0];
    first.enabled = true;
    first.generation = 7;
    first.state = PortState::Contract;
    first.orientation = Some(Orientation::Cc1);
    first.vbus_mv = Some(30_037);
    first.vbus_ok = true;
    first.current_ua = Some(2_650_400);
    first.monitor_mv = Some(30_012);
    first.contract_mv = 20_000;
    first.contract_ma = 3_250;
    first.reserved_mw = 68_250;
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
        number: Port::ALL[usize::from(number) - 1],
        usb2: topology(&[2, number]),
        superspeed,
        devices,
        dfu_refusal: Some("no device".into()),
    };
    Diagnostics {
        status,
        hub: topology(&[2]),
        upstream_mbps: Some(10_000),
        unmapped: None,
        ports: vec![
            PortUsb {
                dfu_refusal: Some("already in DFU".into()),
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
    // A state recorded on the bench, kept in step with what the agent derives from it.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/bench.json");
    let mut bench: Reply = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    if let Reply::State(state) = &mut bench {
        display::fill(state);
    }
    check("bench.json", &bench);
}

#[test]
fn ask_once_only_when_the_software_preference_changes_a_build() {
    let target = |held, latest| Planned {
        ecid: "00020000a5150009".into(),
        hub: "80000000A515000F".into(),
        port: Port::ALL[1],
        device: None,
        offer: Some(Offer {
            held,
            latest,
            problem: None,
        }),
    };
    let single = |held, latest| SoftwareChoice::for_devices(&[target(held, latest)]);
    assert!(single(None, Some(release())).is_none());
    assert!(single(Some(release()), None).is_none());
    assert!(single(Some(release()), Some(release())).is_none());

    let local = Release {
        build: "26B131a".into(),
        ..release()
    };
    let same = single(Some(local.clone()), Some(release())).unwrap();
    assert_eq!(same.local, "Use 26B131a");
    assert_eq!(same.latest, "Use 26B131");

    let imported = Release {
        version: "27.3".into(),
        ..local
    };
    let one = target(Some(imported.clone()), Some(release()));
    let mut other = target(
        Some(imported),
        Some(Release {
            image: None,
            ..release()
        }),
    );
    other.port = Port::ALL[2];
    other.ecid = "00100000a5150007".into();
    let choice = SoftwareChoice::for_devices(&[one.clone(), other.clone()]).unwrap();
    assert_eq!(choice.local, "Use 27.3");
    assert_eq!(choice.latest, "Use 27.2.1");
    other.offer = None;
    let mixed = SoftwareChoice::for_devices(&[one, other]).unwrap();
    assert_eq!(mixed.local, "Prefer Local");
    assert_eq!(mixed.latest, "Prefer Latest");
}

#[test]
fn operations_retain_independent_results() {
    use OperationState::*;
    let jobs = jobs();
    let states = |job: &JobRecord| job.operations.iter().map(|op| op.state).collect::<Vec<_>>();
    assert_eq!(states(&jobs[0]), [Complete, Failed]);
    assert_eq!(states(&jobs[2]), [Running]);
    assert_eq!(states(&jobs[3]), [Failed]);
    assert_eq!(states(&jobs[4]), [Failed]);
    assert_eq!(states(&jobs[5]), [Complete, Complete]);
    assert!(jobs[5].succeeded());
    assert_eq!(states(&jobs[7]), [Unconfirmed, Failed]);
    assert_eq!(states(&jobs[9]), [Unconfirmed]);
    assert_eq!(jobs[6].operations[0], jobs[7].operations[1]);
    assert_eq!(jobs[6].operations[0], jobs[10].operations[1]);
    // A check that found nothing left to do has exactly the same result as applying setup.
    assert_eq!(jobs[8].operations, jobs[1].operations);
    assert_ne!(jobs[8].run.steps, jobs[1].run.steps);
    assert!(jobs[8].succeeded());
    let mut batch = run(vec![
        step(StepKind::Restore, StepState::Active),
        step(StepKind::CheckSetup, StepState::Pending),
    ]);
    assert_eq!(batch.operations().len(), 1);
    batch.steps[0].state = StepState::Complete;
    assert_eq!(batch.operations()[1].state, Running);
    batch.steps[0].erase = Some(EraseVerdict::Unconfirmed);
    batch.steps[1].state = StepState::Complete;
    assert_eq!(batch.operations()[0].state, Unconfirmed);
    batch.steps[0].state = StepState::Failed;
    batch.steps[1].state = StepState::Skipped;
    assert_eq!(batch.operations().len(), 1);
    assert_eq!(batch.operations()[0].state, Failed);
    assert_eq!(
        batch.operations()[0].detail.as_deref(),
        Some("Erase not confirmed")
    );
    batch.steps[0].erase = Some(EraseVerdict::Confirmed {
        evidence: "Data volume erased".into(),
    });
    batch.steps[0].error = Some("The device disconnected".into());
    assert_eq!(
        batch.operations()[0].detail.as_deref(),
        Some("Erase confirmed. The device disconnected")
    );
    batch.steps[0].state = StepState::Active;
    batch.steps[0].error = None;
    batch.steps[0].erase = Some(EraseVerdict::Failed {
        evidence: "Failed to erase volume".into(),
    });
    assert_eq!(batch.operations()[0].state, Running);
}

#[test]
fn port_operations_keep_device_errors_and_distinguish_a_live_prompt_from_a_handoff() {
    let mut run = OperationRun {
        ecid: None,
        steps: vec![
            step(StepKind::Restore, StepState::Complete),
            step(StepKind::CheckSetup, StepState::Complete),
            step(StepKind::SetRegion, StepState::Skipped),
            step(StepKind::Activate, StepState::Active),
            step(StepKind::RequestEnrollment, StepState::Pending),
        ],
    };
    run.steps[3].prompt = Some(PairingPrompt::Trust);
    let operations = run.operations();
    assert_eq!(operations.len(), 2);
    assert_eq!(operations[0].state, OperationState::Complete);
    assert_eq!(operations[1].kind, JobKind::AdvanceSetup);
    assert_eq!(operations[1].state, OperationState::Intervention);
    assert_eq!(
        operations[1].detail.as_deref(),
        Some(PairingPrompt::Trust.instruction(StepKind::Activate))
    );
    assert!(!run.finished());
    run.steps[3] = step(StepKind::Activate, StepState::Complete);
    let message = "Invalid Profile (MCProfileErrorDomain 1000)";
    run.steps[4].state = StepState::Failed;
    run.steps[4].error = Some(message.into());
    assert_eq!(run.operations()[1].detail.as_deref(), Some(message));
    assert_eq!(run.operations()[1].state, OperationState::Failed);
    run.steps[4].state = StepState::OnDevice;
    run.steps[4].error = Some("Sign in on the device.".into());
    assert_eq!(run.operations()[1].state, OperationState::Intervention);
    assert!(run.finished());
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
fn a_request_overrides_only_the_settings_it_names() {
    let wire = r#"{"op":"restore","devices":[{"ecid":"00020000a5150009","build":"26B131"}],"latest":false,"options":{"advance_setup":true,"setup":{"language":"fr-CA"}}}"#;
    let Request::Restore { options, .. } = serde_json::from_str(wire).unwrap() else {
        panic!("expected a restore");
    };
    assert_eq!(options.advance_setup, Some(true));
    assert_eq!(options.shutdown_macs, None);
    assert_eq!(options.setup.language.as_deref(), Some("fr-CA"));
    assert_eq!(options.setup.locale, None);
}

#[test]
fn a_request_with_an_unknown_member_is_rejected() {
    for wire in [
        r#"{"op":"advance_setup","hubs":[],"dry_run":true}"#,
        r#"{"op":"restore_settings","setup":{"region":"AU"}}"#,
    ] {
        assert!(serde_json::from_str::<Request>(wire).is_err(), "{wire}");
    }
}
