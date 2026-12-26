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
    var confirmations: Confirmations
    var supervision: Supervision
    var missing: [Prerequisite]
    var overall: Overall

    /// What to say before each hazard, and whether to still ask.
    struct Confirmations: Codable, Equatable {
        var powerSupply: Confirmation
        var bootPreset: Confirmation

        struct Confirmation: Codable, Equatable {
            var ask: Bool
            var message: String
        }

        subscript(hazard: AgentRequest.Hazard) -> Confirmation {
            switch hazard {
            case .powerSupply: powerSupply
            case .bootPreset: bootPreset
            }
        }
    }

    /// Every port's power policy under a name.
    struct Preset: Codable, Equatable, Identifiable {
        var name: String
        /// In port order.
        var policies: [PowerPolicy]
        /// The hub starts with these policies, before any host connects.
        var boot: Bool
        /// The ports have these policies now.
        var active: Bool
        /// Each port's policy as the agent words it.
        var display: [String]

        var id: String {
            name
        }

        var supplies: Bool {
            policies.contains { $0.mode == .supply }
        }
    }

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
        var hardware: String?
        /// Empty if the agent could not read the hub firmware version.
        var firmware: String
        /// Present when the bundled firmware differs from the installed version.
        var update: FirmwareUpdate?
        var upstreamMbps: Int?
        var supply: Supply
        /// Fixed profiles the external supply offers.
        var supplyProfiles: [SupplyProfile]
        /// The profile in use, at the current the supply's cable can carry.
        var supplyProfile: SupplyProfile?
        /// Current the host's port advertises, unless it is the USB default.
        var hostAllowanceMa: Int?
        /// Current the ports share on host power.
        var hostLimitMa: Int?
        /// Power at the external input.
        var measuredInputMw: Int?
        /// Power at the 5 connectors together.
        var measuredOutputMw: Int?
        /// Why attached devices go without power. The hub needs the power, not each port.
        var shortage: Shortage?
        /// Available only with an external power supply.
        var pool: Pool?
        /// Current monitors are fitted, even when a reading is unavailable.
        var hasPowerMonitors: Bool
        /// A host has claimed the hub.
        var host: Bool
        /// The host accepts restore requests from the hub button.
        var restores: Bool
        var brightness: Int
        var presets: [Preset]
        /// No slot is free for another preset.
        var presetsFull: Bool
        var ports: [Port]
        var notice: String?
        var display: HubDisplay

        var id: String {
            serial
        }
    }

    /// The hub as the agent words it.
    struct HubDisplay: Codable, Equatable {
        /// An access error, else a power shortage.
        var message: String?
        var link: Mark<USBLink>?
        var budget: Budget?
        /// Each port's policy now, as a new preset would store it.
        var policies: [String]
        var power: [Fact]
        var about: [Fact]

        struct Budget: Codable, Equatable {
            var text: String
            var help: String
        }
    }

    /// The port as the agent words it. The app chooses icons, colours and layout.
    struct PortDisplay: Codable, Equatable {
        var name: Name?
        /// Follows the name in Devices.
        var status: Remark?
        /// Follows the name in Power.
        var powerStatus: Remark?
        var policy: String?
        var rating: String?
        var power: Mark<PowerMark>?
        var link: Mark<USBLink>?
        var sharing: Mark<SharingMark>?
        var activity: Activity?
        var note: Remark?
        var details: Details

        struct Name: Codable, Equatable {
            var text: String
            /// Stands in for a device nothing has named.
            var placeholder: Bool
        }

        struct Remark: Codable, Equatable {
            var text: String
            var alert: Bool
        }

        enum PowerMark: String, Codable {
            case on, supply, off, waiting, fault
        }

        enum SharingMark: String, Codable {
            case active, problem
        }

        struct Activity: Codable, Equatable {
            enum Kind: String, Codable {
                case progress, complete, intervention, failed, unconfirmed
            }

            var kind: Kind
            var percent: Int?
            var help: String
            var standalone: Bool = true
        }

        struct Details: Codable, Equatable {
            var identity: [Fact]
            var connection: [Fact]
            var cable: [Fact]
            var connected: [Fact]
            var power: [Fact]
        }
    }

    /// An icon's meaning and its tooltip.
    struct Mark<Kind: Codable & Equatable & Sendable>: Codable, Equatable {
        var kind: Kind
        var help: String
    }

    /// One labelled value in a details pane.
    struct Fact: Codable, Equatable {
        enum Reading: String, Codable {
            case voltage
        }

        var label: String
        var value: String
        var help: String?
        var info: String?
        var alert: Bool
        /// The app keeps this reading current while the fact is on screen.
        var live: Reading?
    }

    struct FirmwareUpdate: Codable, Equatable {
        var version: String
        /// The agent cannot use the ports until the hub installs this version.
        var required: Bool
    }

    enum Supply: String, Codable {
        case external
        case host
        case off
    }

    struct SupplyProfile: Codable, Equatable {
        var millivolts: Int
        var milliamps: Int
    }

    enum Shortage: String, Codable {
        /// The upstream port supplies only the hub, so no port gets power.
        case noPower = "no_power"
        /// Ports share the host power limit, which is reached.
        case limit
    }

    struct Cable: Codable, Equatable {
        let active: Bool
        let supported: Bool
        let milliamps: Int?
        let usb: String?
    }

    struct USBIdentity: Codable, Equatable {
        let vendorId, productId: Int
        let vendor, product: String?
    }

    struct Port: Codable, Equatable, Identifiable {
        var number: Int
        /// Saved on the hub, whatever is connected.
        var label: String?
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
        var usbDevice: USBIdentity?
        /// Behind a third-party USB hub.
        var connectedDevices: [USBIdentity]
        var pdPartner: USBIdentity?
        var orientation: String?
        var cable: Cable?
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
        /// A port can stay on the host while the hub uses PD IN.
        var feed: Supply
        var power: PortPower?
        /// Microamps, positive toward the device.
        var measuredUa: Int?
        /// Includes outstanding offers and conversion losses.
        var reservedMw: Int
        var measuredMw: Int?
        var switchable: Bool
        var powerCycle: Bool
        var powerPolicy: PowerPolicy
        var fault: String?
        var dfu: DfuAction?
        var restart: Bool
        var restore: Bool
        var advanceSetup: SetupAction?
        var job: UInt64?
        /// Image ID for a download blocking this port.
        var awaiting: String?
        var operations: [OperationSummary]
        var hint: Hint?
        /// ID of the missing host prerequisite for this restore.
        var needs: String?
        var display: PortDisplay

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

    enum SupplyVoltage: String, Codable {
        case atSetpoint = "at_setpoint"
        case below, above, unavailable
    }

    enum PortStatus: Codable, Equatable {
        case off
        /// `fault` says what.
        case fault
        /// A restore waits for the image `awaiting` names.
        case waitingForImage
        case working(kind: JobKind, percent: Int?, finishAt: Date?)
        case restarting
        case enteringDfu
        /// The hub signalled DFU, but the host hasn't seen the device enter it.
        case dfuUnconfirmed
        case finished(JobKind)
        case empty
        case waitingForPower
        case supplying(voltage: SupplyVoltage)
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
            case off, fault, working, restarting, finished, empty, supplying, identifying, dfu, recovery, idle
            case waitingForImage = "waiting_for_image"
            case enteringDfu = "entering_dfu"
            case dfuUnconfirmed = "dfu_unconfirmed"
            case waitingForPower = "waiting_for_power"
            case notDfuPort = "not_dfu_port"
            case waitingForUsb = "waiting_for_usb"
            case waitingForDevice = "waiting_for_device"
        }

        private enum CodingKeys: String, CodingKey {
            case state, percent, finishAt, kind, voltage
        }

        init(from decoder: any Decoder) throws {
            let fields = try decoder.container(keyedBy: CodingKeys.self)
            self = switch try fields.decode(State.self, forKey: .state) {
            case .off: .off
            case .fault: .fault
            case .waitingForImage: .waitingForImage
            case .working: try .working(
                    kind: fields.decode(JobKind.self, forKey: .kind),
                    percent: fields.decodeIfPresent(Int.self, forKey: .percent),
                    finishAt: fields.decodeIfPresent(Date.self, forKey: .finishAt)
                )
            case .restarting: .restarting
            case .enteringDfu: .enteringDfu
            case .dfuUnconfirmed: .dfuUnconfirmed
            case .finished: try .finished(
                    fields.decode(JobKind.self, forKey: .kind)
                )
            case .empty: .empty
            case .waitingForPower: .waitingForPower
            case .supplying: try .supplying(voltage: fields.decode(SupplyVoltage.self, forKey: .voltage))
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
            case .finished: .finished
            case .empty: .empty
            case .waitingForPower: .waitingForPower
            case .supplying: .supplying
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
            case let .working(kind, percent, finishAt):
                try fields.encode(kind, forKey: .kind)
                try fields.encodeIfPresent(percent, forKey: .percent)
                try fields.encodeIfPresent(finishAt, forKey: .finishAt)
            case let .finished(kind):
                try fields.encode(kind, forKey: .kind)
            case let .supplying(voltage):
                try fields.encode(voltage, forKey: .voltage)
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
        case usbHub = "usb_hub"
        /// Another hub, wired to this port by its host port.
        case iasis
        /// Whatever a manual output drives.
        case powerSupply = "power_supply"
    }

    /// An Apple device's mode. Debug USB isn't one: see `Port.debugUsb`.
    enum DeviceMode: String, Codable {
        case dfu
        case portDfu = "port_dfu"
        case recovery
        case restore
        case booted
    }

    /// The power agreement with the attached device.
    struct PortPower: Codable, Equatable {
        enum Agreement: String, Codable {
            /// A negotiated USB Power Delivery contract.
            case pd
            /// The current the port advertises at 5 V to a device without a contract.
            case typeC = "type_c"
            /// The voltage and current limit set by the port's policy.
            case supply
        }

        var agreement: Agreement
        var millivolts: Int
        var milliamps: Int
    }

    struct Pool: Codable, Equatable {
        var budgetMw: Int
        var reservedMw: Int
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
        case off, red, green, blue, cyan, amber, purple, white
    }

    /// One active or recent job. Its ID survives agent restarts.
    struct RecordedJob: Codable, Equatable, Identifiable {
        var id: UInt64
        var canCancel: Bool
        var kind: JobKind
        var hub: String
        var port: Int
        var device: String?
        var serial: String?
        var deviceKind: DeviceKind?
        var startedAt: Date
        var finishedAt: Date?
        var operations: [OperationSummary]
        var run: OperationRun
    }

    enum JobKind: String, Codable {
        case restore, revive
        case advanceSetup = "advance_setup"
    }

    struct Hint: Codable, Equatable {
        var title: String
        var detail: String
    }

    struct OperationSummary: Codable, Equatable {
        enum State: String, Codable {
            case running, complete, intervention, failed, unconfirmed
        }

        var kind: JobKind
        var state: State
        var status: String
        var detail: String?
    }

    struct OperationRun: Codable, Equatable {
        var ecid: String?
        var steps: [OperationStep]
    }

    struct OperationStep: Codable, Equatable {
        var kind: StepKind
        var state: StepState
        var installedAt: Date?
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

    enum DfuAction: String, Codable {
        case enter, complete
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
        /// Content digest used in agent requests.
        var id: String
        var os: String
        var version: String
        var build: String
        var bytes: Int64
        var models: [CatalogModel]
        var summary: String?
        var ready: Bool
        var error: String?
        var path: String?
        /// A restore needs this download or stored file.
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
                .map { "Skipped \(UInt64($0.key, radix: 16).map { "0x" + String($0, radix: 16, uppercase: true) } ?? $0.key). \($0.value)" }
                .joined(separator: "\n")
        }
    }

    struct RestorePlan: Codable, Equatable {
        var devices: [Planned]
        var options: RestoreOptions
        var software: SoftwareChoice?
    }

    struct SoftwareChoice: Codable, Equatable {
        var message: String
        var local: String
        var latest: String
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
        func chosen(latest: Bool) -> Release? {
            if latest { self.latest ?? held } else { held ?? self.latest }
        }
    }

    struct Release: Codable, Equatable, Identifiable {
        var image: String?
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
        var ambiguous: Bool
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

nonisolated struct PowerPolicy: Codable, Equatable {
    enum Mode: String, Codable, CaseIterable {
        case automatic, limit, priority, supply

        var title: String {
            self == .supply ? "Power Supply" : rawValue.capitalized
        }
    }

    var mode: Mode
    /// For a limit or priority.
    var watts: Int?
    /// For a supply.
    var millivolts: Int?
    var milliamps: Int?

    /// Whether the hub can set it. A supply moves in 0.02 V and 0.05 A steps.
    var isValid: Bool {
        switch mode {
        case .automatic: true
        case .limit, .priority: watts.map((5 ... 80).contains) == true
        case .supply:
            if let millivolts, let milliamps {
                (4200 ... 20000).contains(millivolts) && millivolts.isMultiple(of: 20) &&
                    (50 ... 4000).contains(milliamps) && milliamps.isMultiple(of: 50)
            } else { false }
        }
    }

    var title: String {
        if let watts { return "\(mode.title) \(watts) W" }
        if let millivolts, let milliamps { return voltageAndCurrent(millivolts, milliamps) }
        return mode.title
    }
}
