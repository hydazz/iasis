import Foundation

nonisolated struct AgentState: Codable, Equatable {
    var version: String
    var hubs: [Hub]
    var updatingHubs: [String]
    var jobs: [RecordedJob]
    var images: ImageStore
    /// The macOS agent always reports sharing.
    var sharing: Sharing
    var restoreSettings: RestoreSettings
    var supervision: Supervision
    var missing: [Prerequisite]
    var overall: Overall

    /// The host at a glance, as the menu bar icon shows it.
    enum Overall: String, Codable, CaseIterable {
        /// No hub is connected.
        case offline
        case ready
        /// A job or image download is under way.
        case busy
        /// A hub notice, port fault or failed job needs attention.
        case attention
    }

    struct Hub: Codable, Equatable, Identifiable {
        var serial: String
        /// Empty for an unnamed hub. Only renaming uses it; everything else shows `title`.
        var name: String
        /// The name, or Iasis, with enough of the serial to tell apart hubs that share it.
        var title: String
        var session: UInt32?
        /// Empty if the agent could not read the hub firmware version.
        var firmware: String
        /// Present when the bundled firmware differs from the installed version.
        var update: FirmwareUpdate?
        var upstreamMbps: Int?
        var supply: Supply
        /// Why attached devices go without power. The hub needs the power, not each port.
        var shortage: Shortage?
        /// Available only with an external power supply.
        var pool: Pool?
        /// A host has claimed the hub.
        var host: Bool
        /// The host accepts restore requests from the hub button.
        var restores: Bool
        var brightness: Int
        var ports: [Port]
        var notice: String?

        var id: String {
            serial
        }
    }

    struct FirmwareUpdate: Codable, Equatable {
        var version: String
        /// The agent cannot use the ports until the hub installs this version.
        var required: Bool
    }

    enum Supply: String, Codable {
        case brick
        case host
        case off
    }

    enum Shortage: String, Codable {
        /// The upstream port supplies only the hub, so no port gets power.
        case noPower = "no_power"
        /// Ports share the host power limit, which is reached.
        case limit

        var title: String {
            switch self {
            case .noPower: "Needs Power"
            case .limit: "Power Limit Reached"
            }
        }
    }

    struct Port: Codable, Equatable, Identifiable {
        var number: Int
        var generation: UInt32
        var enabled: Bool
        var occupied: Bool
        /// One summary of the port for lists and icons. The fields below keep their own facts,
        /// since several can hold at once.
        var status: PortStatus
        /// The agent retains the name and identifiers across a device restart.
        var device: String?
        var kind: DeviceKind?
        var downstreamHub: String?
        var model: String?
        var serial: String?
        var system: SystemVersion?
        var ecid: String?
        var usb: USB?
        var mode: DeviceMode?
        var light: Light
        var link: USBLink?
        /// The link's signalling rate, when the host enumerated the device on it.
        var linkMbps: Int?
        /// The host sees Apple Debug USB on this port, possibly beside a direct link.
        var debugUsb: Bool
        var power: PortPower?
        /// Reserved power, in milliwatts.
        var allocatedMw: Int
        var fault: String?
        var dfu: Bool
        var reboot: Bool
        var restore: Bool
        var advanceSetup: SetupAction?
        /// The job whose steps `run` shows.
        var job: UInt64?
        /// Image ID for a download blocking this port.
        var awaiting: String?
        var run: OperationRun?
        /// ID of the missing host prerequisite for this restore.
        var needs: String?

        var id: Int {
            number
        }
    }

    enum USB: String, Codable {
        case absent
        /// Windows found the device but hasn't bound a driver to its USB interface.
        case interfaceUnavailable = "interface_unavailable"
        case other
        /// Multiple USB devices share the port.
        case ambiguous
        case apple
    }

    enum PortStatus: Codable, Equatable {
        case off
        /// `fault` says what.
        case fault
        /// A restore waits for the image `awaiting` names.
        case waitingForImage
        case working(step: StepKind, percent: Int?, finishAt: Date?)
        case restarting
        case enteringDfu
        /// The hub signalled DFU, but the host hasn't seen the device enter it.
        case dfuUnconfirmed
        /// A step handed over to someone at the device. The step's `error` says what to do.
        case continueOnDevice
        /// The port's job has ended. `job` and `run` hold the details.
        case finished(JobKind, Outcome)
        case empty
        case waitingForPower
        /// The Mac reports that this connector can't take it into DFU.
        case notDfuPort
        case identifying
        /// An Apple device answers the hub but shows nothing on USB.
        case waitingForUsb
        /// Only Debug USB has appeared and the device hasn't identified itself.
        case waitingForDevice
        /// An idle device in DFU.
        case dfu
        /// An idle device in recovery.
        case recovery
        /// A device or charger is attached and nothing is pending.
        case idle

        private enum State: String, Codable {
            case off, fault, working, restarting, finished, empty, identifying, dfu, recovery, idle
            case waitingForImage = "waiting_for_image"
            case enteringDfu = "entering_dfu"
            case dfuUnconfirmed = "dfu_unconfirmed"
            case continueOnDevice = "continue_on_device"
            case waitingForPower = "waiting_for_power"
            case notDfuPort = "not_dfu_port"
            case waitingForUsb = "waiting_for_usb"
            case waitingForDevice = "waiting_for_device"
        }

        private enum CodingKeys: String, CodingKey {
            case state, step, percent, finishAt, kind, outcome
        }

        init(from decoder: any Decoder) throws {
            let fields = try decoder.container(keyedBy: CodingKeys.self)
            self = switch try fields.decode(State.self, forKey: .state) {
            case .off: .off
            case .fault: .fault
            case .waitingForImage: .waitingForImage
            case .working: try .working(
                    step: fields.decode(StepKind.self, forKey: .step),
                    percent: fields.decodeIfPresent(Int.self, forKey: .percent),
                    finishAt: fields.decodeIfPresent(Date.self, forKey: .finishAt)
                )
            case .restarting: .restarting
            case .enteringDfu: .enteringDfu
            case .dfuUnconfirmed: .dfuUnconfirmed
            case .continueOnDevice: .continueOnDevice
            case .finished: try .finished(
                    fields.decode(JobKind.self, forKey: .kind),
                    fields.decode(Outcome.self, forKey: .outcome)
                )
            case .empty: .empty
            case .waitingForPower: .waitingForPower
            case .notDfuPort: .notDfuPort
            case .identifying: .identifying
            case .waitingForUsb: .waitingForUsb
            case .waitingForDevice: .waitingForDevice
            case .dfu: .dfu
            case .recovery: .recovery
            case .idle: .idle
            }
        }

        func encode(to encoder: any Encoder) throws {
            var fields = encoder.container(keyedBy: CodingKeys.self)
            let state: State = switch self {
            case .off: .off
            case .fault: .fault
            case .waitingForImage: .waitingForImage
            case .working: .working
            case .restarting: .restarting
            case .enteringDfu: .enteringDfu
            case .dfuUnconfirmed: .dfuUnconfirmed
            case .continueOnDevice: .continueOnDevice
            case .finished: .finished
            case .empty: .empty
            case .waitingForPower: .waitingForPower
            case .notDfuPort: .notDfuPort
            case .identifying: .identifying
            case .waitingForUsb: .waitingForUsb
            case .waitingForDevice: .waitingForDevice
            case .dfu: .dfu
            case .recovery: .recovery
            case .idle: .idle
            }
            try fields.encode(state, forKey: .state)
            switch self {
            case let .working(step, percent, finishAt):
                try fields.encode(step, forKey: .step)
                try fields.encodeIfPresent(percent, forKey: .percent)
                try fields.encodeIfPresent(finishAt, forKey: .finishAt)
            case let .finished(kind, outcome):
                try fields.encode(kind, forKey: .kind)
                try fields.encode(outcome, forKey: .outcome)
            default:
                break
            }
        }
    }

    /// The kind of Apple device, from its name or what it reports to the hub.
    enum DeviceKind: String, Codable {
        /// A Mac whose form isn't known.
        case mac
        case macBook = "macbook"
        case macMini = "mac_mini"
        case macStudio = "mac_studio"
        case macPro = "mac_pro"
        case iMac = "imac"
        case iPad = "ipad"
        case iPhone = "iphone"
        case iPod = "ipod"
        case homePod = "homepod"
        case homePodMini = "homepod_mini"
        case appleTV = "apple_tv"
        case appleWatch = "apple_watch"
        case appleVision = "apple_vision"
        /// Another hub, wired to this port by its host port.
        case iasis
    }

    /// An Apple device's mode. Debug USB isn't one: see `Port.debugUsb`.
    enum DeviceMode: String, Codable {
        case dfu
        case portDfu = "port_dfu"
        case recovery
        case restore
        case booted
    }

    /// The power agreement with the attached device. Iasis doesn't measure what the device draws.
    struct PortPower: Codable, Equatable {
        enum Agreement: String, Codable {
            /// A negotiated USB Power Delivery contract.
            case pd
            /// The current the port advertises at 5 V to a device without a contract.
            case typeC = "type_c"
        }

        var agreement: Agreement
        var millivolts: Int
        var milliamps: Int
    }

    struct Pool: Codable, Equatable {
        var budgetMw: Int
        var allocatedMw: Int
    }

    struct SetupLanguage: Codable, Equatable {
        var language: String
        var locale: String
    }

    /// What the agent does after each erase, for every client and the hubs' Restore holds.
    struct RestoreSettings: Codable, Equatable {
        var shutdownMacs: Bool
        var advanceSetup: Bool
        var setup: SetupOptions
    }

    struct SetupOptions: Codable, Equatable {
        var language: String
        var locale: String
        var enroll: Bool
    }

    struct Sharing: Codable, Equatable {
        var enabled: Bool
        var ready: Bool
        var problem: String?
        var ports: [Port]

        struct Port: Codable, Equatable {
            var hub: String
            var port: Int
            var active: Bool
            var problem: String?
        }
    }

    struct Prerequisite: Codable, Equatable, Identifiable {
        var id: String
        var name: String
        var url: String?
        var reason: String
    }

    struct Supervision: Codable, Equatable {
        /// X.509 common name.
        var name: String?
        /// Base64-encoded DER certificate.
        var certificate: String?
        /// The certificate's SHA-256 digest in colon-separated hex.
        var fingerprint: String?
        var problem: String?
    }

    enum USBLink: String, Codable {
        case usb, usb2, usb3

        var title: String {
            switch self {
            case .usb: "USB"
            case .usb2: "USB 2"
            case .usb3: "USB 3"
            }
        }

        /// Such as "USB 3 (10 Gb/s)".
        func title(mbps: Int?) -> String {
            guard let mbps else { return title }
            return "\(title) (\(mbps >= 1000 ? "\(mbps / 1000) Gb/s" : "\(mbps) Mb/s"))"
        }
    }

    struct Progress: Codable, Equatable {
        var name: String
        var percent: UInt8
    }

    struct Light: Codable, Equatable {
        var hue: Hue
        var pulse: Bool
        var dim: Bool
    }

    enum Hue: String, Codable {
        case off, red, green, blue, amber, purple, white
    }

    /// One active or recent operation. Its ID survives agent restarts.
    struct RecordedJob: Codable, Equatable, Identifiable {
        var id: UInt64
        var kind: JobKind
        var hub: String
        var port: Int
        var device: String?
        var serial: String?
        var deviceKind: DeviceKind?
        var startedAt: Date
        var finishedAt: Date?
        /// The whole job's result once it has finished. Each step keeps its own.
        var outcome: Outcome?
        var run: OperationRun
    }

    enum JobKind: String, Codable {
        case restore, revive
        case advanceSetup = "advance_setup"
    }

    enum Outcome: String, Codable {
        case succeeded
        /// The first step succeeded, and a later one failed or was handed over to the device.
        case partial
        case failed
        /// The device left before it reported a result.
        case unconfirmed
    }

    struct OperationRun: Codable, Equatable {
        var ecid: String?
        var steps: [OperationStep]
    }

    struct OperationStep: Codable, Equatable {
        var kind: StepKind
        var state: StepState
        var system: SystemVersion?
        var language: SetupLanguage?
        var progress: Progress?
        var prompt: PairingPrompt?
        var estimatedCompletionAt: Date?
        var error: String?
        var erase: EraseVerdict?
    }

    struct EraseVerdict: Codable, Equatable {
        enum Status: String, Codable { case confirmed, failed, unconfirmed }
        var status: Status
        var evidence: String?
    }

    enum SetupAction: String, Codable {
        case check, advance, complete
    }

    enum PairingPrompt: String, Codable {
        case trust, unlock
    }

    enum StepKind: String, Codable {
        case restore, revive
        case checkSetup = "check_setup"
        case setRegion = "set_region"
        case activate
        case requestEnrollment = "request_enrollment"
    }

    enum StepState: String, Codable {
        case pending, active, complete, failed, unconfirmed, skipped
        case onDevice = "on_device"
        case notStarted = "not_started"
    }

    struct SystemVersion: Codable, Equatable {
        var os: String
        var version: String
        var build: String
    }

    struct ImageStore: Codable, Equatable {
        var error: String?
        var images: [Image]
        var fetch: Fetch?

        var fetching: Image? {
            images.first { $0.id == fetch?.id }
        }
    }

    struct Image: Codable, Equatable, Identifiable {
        /// Archive name used in agent requests.
        var id: String
        var os: String
        var version: String
        var build: String
        var bytes: Int64
        var models: [String]
        var ready: Bool
        var error: String?
        var path: String?
        /// True for catalog downloads, false for files imported by the user.
        var inUse: Bool

        var title: String {
            os.isEmpty ? version : "\(os) \(version)"
        }
    }

    struct Submission: Codable, Equatable {
        var jobs: [String: UInt64]
        var skipped: [String: String]

        var warnings: String {
            skipped.sorted { $0.key < $1.key }
                .map { "Skipped \($0.key). \($0.value)" }
                .joined(separator: "\n")
        }
    }

    struct RestorePlan: Codable, Equatable {
        var devices: [Planned]
        var skipped: [String]
    }

    struct Planned: Codable, Equatable {
        var hub: String
        var port: Int
        var ecid: String
        /// The model's catalog name. Nil when the catalog doesn't list the model.
        var device: String?
        /// Nil until the agent identifies the device model.
        var offer: Offer?
    }

    struct Offer: Codable, Equatable {
        /// Newest release that the catalog lists as signed for this model.
        var latest: Release?
        /// Newest compatible local image eligible for this restore.
        var held: Release?
        var problem: String?
        /// `latest` isn't `held`, so preferring the latest downloads it.
        var newer: Bool

        /// The release a device gets: the stored one, unless `latest` asks for a newer one or
        /// none is stored.
        func chosen(latest: Bool) -> Release? {
            if let held, !(latest && newer) { held } else { self.latest }
        }
    }

    struct Release: Codable, Equatable, Identifiable {
        var os: String
        var version: String
        var build: String
        var bytes: Int64

        var id: String {
            build
        }

        var title: String {
            os.isEmpty ? version : "\(os) \(version)"
        }
    }

    struct CatalogModel: Codable, Equatable, Identifiable {
        var kind: DeviceKind?
        var identifier: String
        var name: String

        var id: String {
            identifier
        }
    }

    struct Fetch: Codable, Equatable {
        var id: String
        var version: String
        var build: String
        var bytes: Int64
        var done: Int64
        var estimatedCompletionAt: Date?

        var fraction: Double {
            bytes > 0 ? Double(done) / Double(bytes) : 0
        }

        var percent: Int64 {
            done * 100 / max(bytes, 1)
        }
    }
}
