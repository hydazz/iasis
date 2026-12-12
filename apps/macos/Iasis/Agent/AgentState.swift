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

    func title(for hub: Hub) -> String {
        let matches = hubs.filter { $0.displayName.caseInsensitiveCompare(hub.displayName) == .orderedSame }
        guard matches.count > 1 else { return hub.displayName }
        let suffix = hub.serial.suffix(4)
        let unique = !matches.contains { $0.serial != hub.serial && $0.serial.hasSuffix(suffix) }
        return "\(hub.displayName) · \(unique ? String(suffix) : hub.serial)"
    }

    struct Hub: Codable, Equatable, Identifiable {
        var serial: String
        var name: String
        var session: UInt32?
        /// Empty if the agent could not read the hub firmware version.
        var firmware: String
        /// Present when the bundled firmware differs from the installed version.
        var update: FirmwareUpdate?
        var upstreamMbps: Int?
        var supply: Supply
        /// Available only with an external power supply.
        var pool: Pool?
        var restorePowerWarning: String?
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

        var displayName: String {
            name.isEmpty ? "Iasis" : name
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

    struct Port: Codable, Equatable, Identifiable {
        var number: Int
        var generation: UInt32
        var occupied: Bool
        /// The agent retains the name and identifiers across a device restart.
        var device: String?
        var model: String?
        var serial: String?
        var system: SystemVersion?
        var ecid: String?
        var usb: USB?
        var mode: AppleMode?
        var light: Light
        var hint: Hint?
        var link: USBLink?
        /// The link's signalling rate, when the host enumerated the device on it.
        var linkMbps: Int?
        var power: PortPower?
        /// Reserved power, in milliwatts.
        var allocatedMw: Int
        var fault: String?
        var dfu: Bool
        var reboot: Bool
        var restore: Bool
        /// Setup steps left, or nil when the device can't take Advance Setup.
        var advanceSetup: [StepKind]?
        var enabled: Bool
        var job: Job?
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

    enum Hint: String, Codable {
        case restarting
        case enteringDfu = "entering_dfu"
        case dfuNotConfirmed = "dfu_not_confirmed"
        case waitingForImage = "waiting_for_image"
        case continueOnDevice = "continue_on_device"
        case waitingForPower = "waiting_for_power"
        case unlock
        case notDfuPort = "not_dfu_port"
        case identifying
    }

    enum AppleMode: String, Codable {
        case dfu
        case portDfu = "port_dfu"
        case recovery
        case kis
        case kisDfu = "kis_dfu"
        case restore
        case booted
    }

    struct PortPower: Codable, Equatable {
        enum Source: String, Codable {
            case pd, usb
        }

        var source: Source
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

    struct Job: Codable, Equatable {
        var operation: Operation
        var phase: RestorePhase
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

    enum RestorePhase: String, Codable {
        case preparing = "Preparing"
        case running = "Running"
        case reported = "Reported"
        case unconfirmed = "Unconfirmed"
        case failed = "Failed"
    }

    enum Operation: String, Codable {
        case restore, revive

        var title: String {
            switch self {
            case .restore: "Restore"
            case .revive: "Revive"
            }
        }

        var running: String {
            switch self {
            case .restore: "Restoring"
            case .revive: "Reviving"
            }
        }
    }

    struct RecordedJob: Codable, Equatable, Identifiable {
        var id: UInt64
        var hub: String
        var port: Int
        var device: String?
        var serial: String?
        var run: OperationRun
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
        var estimatedCompletionAt: Date?
        var error: String?
        var erase: EraseVerdict?
    }

    struct EraseVerdict: Codable, Equatable {
        enum Status: String, Codable { case confirmed, failed, unconfirmed }
        var status: Status
        var evidence: String?
    }

    enum StepKind: String, Codable {
        case restore, revive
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

        var newer: Release? {
            guard let held, let latest else { return nil }
            let version = held.version.compare(latest.version, options: .numeric)
            let older = version == .orderedSame
                ? held.build.compare(latest.build, options: .numeric) == .orderedAscending
                : version == .orderedAscending
            return older ? latest : nil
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
