import Foundation

nonisolated enum DeviceOperation: String, Codable {
    case restore, revive
}

nonisolated enum AgentRequest: Encodable, Equatable {
    case state
    case watch
    case plan(hubs: [RestoreSelection], operation: DeviceOperation)
    /// The caller must confirm the erase before sending this request.
    case restore(devices: [ConfirmedDevice], latest: Bool, options: RestoreOptions)
    case revive(hubs: [RestoreSelection], latest: Bool)
    case cancelJob(id: UInt64)
    case dfu(hubs: [RestoreSelection])
    case restart(hubs: [RestoreSelection])
    case advanceSetup(hubs: [RestoreSelection])
    case power(hub: String, port: Int, on: Bool, supply: AgentState.SupplyProfile? = nil)
    case setPowerPolicy(hub: String, ports: [Int], policy: PowerPolicy)
    /// An empty label clears it.
    case setPortLabel(hub: String, port: Int, label: String)
    case powerCycle(hubs: [RestoreSelection])
    case debugUsb(hub: String, port: Int, on: Bool)
    /// Stores the ports' power policies, replacing a preset of that name.
    case savePreset(hub: String, name: String)
    /// Keeps the preset's policies and its place as the boot preset.
    case renamePreset(hub: String, name: String, to: String)
    case applyPreset(hub: String, name: String)
    case removePreset(hub: String, name: String)
    /// A nil name starts the hub with every port on Automatic.
    case setBootPreset(hub: String, name: String?)
    case rename(hub: String, name: String)
    case brightness(hub: String, percent: Int)
    /// A nil length selects the bundled firmware. Otherwise the UF2 follows the request.
    case update(hub: String, bytes: Int64?)
    case sharing(enabled: Bool)
    /// Changes the restore settings `options` names and keeps the rest.
    case restoreSettings(RestoreOptions)
    /// Whether the CLI and apps ask before a hazard.
    case setConfirmation(hazard: Hazard, ask: Bool)
    /// Generates an identity when the agent has none.
    case createSupervision
    case checkSupervisionAccess
    /// Replaces the current identity with a base64-encoded PKCS #12 archive.
    case importSupervision(pkcs12: String, password: String)
    case exportSupervision(password: String)
    /// A nil build selects the newest signed release for this model.
    case download(model: String, build: String?)
    case releases(model: String)
    case importImage(name: String, bytes: Int64)
    case cancelDownload(image: String)
    case retryDownload(image: String)
    case remove(image: String)
    case catalog
    case diagnostics(hub: String)
    case timeline(hub: String, port: Int, samples: Bool)
    case report

    /// An action that can damage what's connected.
    enum Hazard: String, Codable {
        /// Setting a supply voltage, or applying a preset that has one.
        case powerSupply = "power_supply"
        /// Starting the hub with a preset that has a supply.
        case bootPreset = "boot_preset"
    }

    /// Number of binary payload bytes following the JSON line.
    var payload: Int64 {
        switch self {
        case let .importImage(_, bytes): bytes
        case let .update(_, bytes): bytes ?? 0
        default: 0
        }
    }

    private enum CodingKeys: String, CodingKey {
        case op, operation, hub, hubs, devices, port, ports, policy, label, name, on, supply, percent, bytes, model, build, enabled, image, latest, pkcs12, password, options, id, hazard, ask, to, samples
    }

    func line() throws -> Data {
        var line = try JSONEncoder().encode(self)
        line.append(0x0A)
        return line
    }

    func encode(to encoder: any Encoder) throws {
        var fields = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .state:
            try fields.encode("state", forKey: .op)
        case .watch:
            try fields.encode("watch", forKey: .op)
        case let .plan(hubs, operation):
            try fields.encode(operation, forKey: .operation)
            try fields.encode("plan", forKey: .op)
            try fields.encode(hubs, forKey: .hubs)
        case let .restore(devices, latest, options):
            try fields.encode("restore", forKey: .op)
            try fields.encode(devices, forKey: .devices)
            try fields.encode(latest, forKey: .latest)
            try fields.encode(options, forKey: .options)
        case let .revive(hubs, latest):
            try fields.encode("revive", forKey: .op)
            try fields.encode(hubs, forKey: .hubs)
            try fields.encode(latest, forKey: .latest)
        case let .cancelJob(id):
            try fields.encode("cancel_job", forKey: .op)
            try fields.encode(id, forKey: .id)
        case let .dfu(hubs):
            try fields.encode("dfu", forKey: .op)
            try fields.encode(hubs, forKey: .hubs)
        case let .restart(hubs):
            try fields.encode("restart", forKey: .op)
            try fields.encode(hubs, forKey: .hubs)
        case let .advanceSetup(hubs):
            try fields.encode("advance_setup", forKey: .op)
            try fields.encode(hubs, forKey: .hubs)
        case let .power(hub, port, on, supply):
            try fields.encode("power", forKey: .op)
            try fields.encode(hub, forKey: .hub)
            try fields.encode(port, forKey: .port)
            try fields.encode(on, forKey: .on)
            try fields.encodeIfPresent(supply, forKey: .supply)
        case let .setPowerPolicy(hub, ports, policy):
            try fields.encode("set_power_policy", forKey: .op)
            try fields.encode(hub, forKey: .hub)
            try fields.encode(ports, forKey: .ports)
            try fields.encode(policy, forKey: .policy)
        case let .setPortLabel(hub, port, label):
            try fields.encode("set_port_label", forKey: .op)
            try fields.encode(hub, forKey: .hub)
            try fields.encode(port, forKey: .port)
            try fields.encode(label, forKey: .label)
        case let .powerCycle(hubs):
            try fields.encode("power_cycle", forKey: .op)
            try fields.encode(hubs, forKey: .hubs)
        case let .debugUsb(hub, port, on):
            try fields.encode("debug_usb", forKey: .op)
            try fields.encode(hub, forKey: .hub)
            try fields.encode(port, forKey: .port)
            try fields.encode(on, forKey: .on)
        case let .savePreset(hub, name):
            try fields.encode("save_preset", forKey: .op)
            try fields.encode(hub, forKey: .hub)
            try fields.encode(name, forKey: .name)
        case let .renamePreset(hub, name, to):
            try fields.encode("rename_preset", forKey: .op)
            try fields.encode(hub, forKey: .hub)
            try fields.encode(name, forKey: .name)
            try fields.encode(to, forKey: .to)
        case let .applyPreset(hub, name):
            try fields.encode("apply_preset", forKey: .op)
            try fields.encode(hub, forKey: .hub)
            try fields.encode(name, forKey: .name)
        case let .removePreset(hub, name):
            try fields.encode("remove_preset", forKey: .op)
            try fields.encode(hub, forKey: .hub)
            try fields.encode(name, forKey: .name)
        case let .setBootPreset(hub, name):
            try fields.encode("set_boot_preset", forKey: .op)
            try fields.encode(hub, forKey: .hub)
            try fields.encode(name, forKey: .name)
        case let .rename(hub, name):
            try fields.encode("rename", forKey: .op)
            try fields.encode(hub, forKey: .hub)
            try fields.encode(name, forKey: .name)
        case let .brightness(hub, percent):
            try fields.encode("brightness", forKey: .op)
            try fields.encode(hub, forKey: .hub)
            try fields.encode(percent, forKey: .percent)
        case let .update(hub, bytes):
            try fields.encode("update", forKey: .op)
            try fields.encode(hub, forKey: .hub)
            try fields.encode(bytes, forKey: .bytes)
        case let .sharing(enabled):
            try fields.encode("sharing", forKey: .op)
            try fields.encode(enabled, forKey: .enabled)
        case let .restoreSettings(options):
            try fields.encode("restore_settings", forKey: .op)
            try options.encode(to: encoder)
        case let .setConfirmation(hazard, ask):
            try fields.encode("set_confirmation", forKey: .op)
            try fields.encode(hazard, forKey: .hazard)
            try fields.encode(ask, forKey: .ask)
        case .createSupervision:
            try fields.encode("create_supervision", forKey: .op)
        case .checkSupervisionAccess:
            try fields.encode("check_supervision_access", forKey: .op)
        case let .importSupervision(pkcs12, password):
            try fields.encode("import_supervision", forKey: .op)
            try fields.encode(pkcs12, forKey: .pkcs12)
            try fields.encode(password, forKey: .password)
        case let .exportSupervision(password):
            try fields.encode("export_supervision", forKey: .op)
            try fields.encode(password, forKey: .password)
        case let .download(model, build):
            try fields.encode("download", forKey: .op)
            try fields.encode(model, forKey: .model)
            try fields.encode(build, forKey: .build)
        case let .releases(model):
            try fields.encode("releases", forKey: .op)
            try fields.encode(model, forKey: .model)
        case let .importImage(name, bytes):
            try fields.encode("import", forKey: .op)
            try fields.encode(name, forKey: .name)
            try fields.encode(bytes, forKey: .bytes)
        case let .cancelDownload(image):
            try fields.encode("cancel_download", forKey: .op)
            try fields.encode(image, forKey: .image)
        case let .retryDownload(image):
            try fields.encode("retry_download", forKey: .op)
            try fields.encode(image, forKey: .image)
        case let .remove(image):
            try fields.encode("remove", forKey: .op)
            try fields.encode(image, forKey: .image)
        case .catalog:
            try fields.encode("catalog", forKey: .op)
        case let .timeline(hub, port, samples):
            try fields.encode("timeline", forKey: .op)
            try fields.encode(samples, forKey: .samples)
            try fields.encode(hub, forKey: .hub)
            try fields.encode(port, forKey: .port)
        case let .diagnostics(hub):
            try fields.encode("diagnostics", forKey: .op)
            try fields.encode(hub, forKey: .hub)
        case .report:
            try fields.encode("report", forKey: .op)
        }
    }
}

nonisolated enum AgentReply: Decodable, Equatable {
    case ok
    case firmwareCurrent
    case error(String)
    case state(AgentState)
    case catalog([AgentState.CatalogModel])
    case releases([AgentState.Release])
    case plan(AgentState.RestorePlan)
    case preparing(String)
    case prepared([RestoreSelection])
    case submission(AgentState.Submission)
    case jobs([UInt64])
    case supervision(String)
    case report(String)
    case timeline(Timeline)

    private enum CodingKeys: String, CodingKey {
        case error, state, catalog, releases, plan, preparing, prepared, submission, jobs, supervision, report, timeline
    }

    init(line: Data) throws {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        decoder.dateDecodingStrategy = .iso8601
        self = try decoder.decode(Self.self, from: line)
    }

    init(from decoder: any Decoder) throws {
        if let fields = try? decoder.container(keyedBy: CodingKeys.self) {
            if let message = try fields.decodeIfPresent(String.self, forKey: .error) {
                self = .error(message)
            } else if let models = try fields.decodeIfPresent([AgentState.CatalogModel].self, forKey: .catalog) {
                self = .catalog(models)
            } else if let releases = try fields.decodeIfPresent([AgentState.Release].self, forKey: .releases) {
                self = .releases(releases)
            } else if let planned = try fields.decodeIfPresent(AgentState.RestorePlan.self, forKey: .plan) {
                self = .plan(planned)
            } else if let message = try fields.decodeIfPresent(String.self, forKey: .preparing) {
                self = .preparing(message)
            } else if let hubs = try fields.decodeIfPresent([RestoreSelection].self, forKey: .prepared) {
                self = .prepared(hubs)
            } else if let submission = try fields.decodeIfPresent(AgentState.Submission.self, forKey: .submission) {
                self = .submission(submission)
            } else if let jobs = try fields.decodeIfPresent([UInt64].self, forKey: .jobs) {
                self = .jobs(jobs)
            } else if let identity = try fields.decodeIfPresent(String.self, forKey: .supervision) {
                self = .supervision(identity)
            } else if let timeline = try fields.decodeIfPresent(Timeline.self, forKey: .timeline) {
                self = .timeline(timeline)
            } else if let report = try fields.decodeIfPresent(String.self, forKey: .report) {
                self = .report(report)
            } else {
                self = try .state(fields.decode(AgentState.self, forKey: .state))
            }
        } else {
            let value = try decoder.singleValueContainer()
            switch try value.decode(String.self) {
            case "ok": self = .ok
            case "firmware_current": self = .firmwareCurrent
            default: throw DecodingError.dataCorruptedError(in: value, debugDescription: "Unknown agent reply.")
            }
        }
    }
}

/// The agent checks the hub session and each attachment before acting on a selection.
nonisolated struct RestoreSelection: Codable, Equatable {
    let hub: String
    let session: UInt32
    var targets: [RestoreTarget]
}

/// The build selected from the device's offer. A nil build lets `latest` decide.
nonisolated struct ConfirmedDevice: Encodable, Equatable {
    let ecid: String
    let build: String?
}

nonisolated struct RestoreTarget: Codable, Equatable {
    let port: Int
    let generation: UInt32
    var ecid: String?
}

/// Restore settings to change. Nil fields keep their current value.
nonisolated struct RestoreOptions: Codable, Equatable {
    var shutdownMacs: Bool?
    var advanceSetup: Bool?
    var setup: Setup?

    nonisolated struct Setup: Codable, Equatable {
        var language: String?
        var locale: String?
        var enroll: Bool?
    }

    private enum RequestKeys: String, CodingKey {
        case shutdownMacs = "shutdown_macs", advanceSetup = "advance_setup", setup
    }

    func encode(to encoder: any Encoder) throws {
        var fields = encoder.container(keyedBy: RequestKeys.self)
        try fields.encodeIfPresent(shutdownMacs, forKey: .shutdownMacs)
        try fields.encodeIfPresent(advanceSetup, forKey: .advanceSetup)
        try fields.encodeIfPresent(setup, forKey: .setup)
    }
}

/// A port's voltage and events since the previous batch.
nonisolated struct Timeline: Codable, Equatable {
    struct Sample: Codable, Equatable {
        let ms: Int
        let mv: Int?
        let events: [Event]?
        /// A scan from a hub with current monitors, with its own start time.
        var current: Current?
    }

    struct Current: Codable, Equatable {
        let ms: Int
        /// Microamps, positive toward the device.
        let ua: Int?
    }

    struct Event: Codable, Equatable {
        let label: String
        let contractMv: Int?
        let fault: Bool
        let observed: Bool
    }

    let averageMv: Int?
    let samples: [Sample]
}
