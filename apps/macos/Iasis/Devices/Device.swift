import Foundation

struct Device: Identifiable, Equatable {
    struct ID: Codable, Hashable {
        let hub: String, port: Int
    }

    let hubTitle: String
    let hubSupply: AgentState.Supply
    let serial: String
    let session: UInt32?
    let port: AgentState.Port
    let job: AgentState.RecordedJob?
    let sharing: AgentState.Sharing.Port?
    var needs: AgentState.Prerequisite?

    var id: ID {
        ID(hub: serial, port: port.number)
    }

    var sharesInternet: Bool {
        sharing?.active == true
    }

    /// During a restart the agent retains the identity while the port is unoccupied.
    var isPresent: Bool {
        port.enabled && (port.occupied || port.device != nil)
    }

    var name: String? {
        guard port.enabled else { return nil }
        if let name = port.device { return name }
        if isSupply { return "Power Supply" }
        if port.status == .identifying { return "Identifying…" }
        return port.occupied ? "Unknown Device" : nil
    }

    /// A supply drives the port even without a USB device.
    private var isSupply: Bool {
        port.occupied && port.powerPolicy.mode == .supply
    }

    var alternateSource: String? {
        port.enabled && port.feed != .off && port.feed != hubSupply ? port.feed.title : nil
    }

    var powerMark: PowerMark? {
        if let fault = port.fault { return .fault(fault) }
        if !port.enabled { return .off }
        if port.status == .waitingForPower { return .waiting }
        guard port.feed != .off else { return nil }
        return port.power?.agreement == .supply ? .supply : .on
    }

    var powerHelp: String {
        switch powerMark {
        case let .fault(reason): reason
        case .waiting: ["Waiting for power", port.hint?.detail].compactMap(\.self).joined(separator: ". ")
        case .off: "Power off"
        default: port.power.map { "\($0.quantity) \($0.reading)" } ?? "\(port.feed.title) power"
        }
    }

    var output: String? {
        switch port.status {
        case .supplying(.below): "Below setpoint"
        case .supplying(.above): "Above setpoint"
        case .supplying(.unavailable): "Voltage unavailable"
        default: nil
        }
    }

    static func shortName(_ name: String) -> String {
        name.components(separatedBy: " (").first ?? name
    }

    /// Anything attached has a symbol. A device the agent hasn't identified gets the unknown one.
    var symbol: String? {
        if isSupply { return DeviceSymbol.supply }
        return isPresent ? port.kind.map(DeviceSymbol.kind) ?? DeviceSymbol.unknown : nil
    }

    var hasIdentity: Bool {
        port.mode != nil || port.system != nil || port.usbDevice != nil || port.serial != nil || ecid != nil
    }

    var state: String? {
        switch port.mode {
        case .dfu: "DFU"
        case .portDfu: "Port DFU"
        case .recovery: "Recovery"
        case .restore: "Restore"
        case .booted: "Booted"
        case nil: nil
        }
    }

    /// The USB connection, including routing over the debug pins.
    var usb: String? {
        guard let link = port.link?.title(mbps: port.linkMbps) else { return port.debugUsb ? "Debug USB" : nil }
        return port.debugUsb ? "\(link), Debug USB" : link
    }

    /// Matches the hexadecimal ECID shown in Apple Configurator.
    var ecid: String? {
        port.ecid.flatMap { UInt64($0, radix: 16) }.map { "0x" + String($0, radix: 16, uppercase: true) }
    }

    var note: Note? {
        if let fault = port.fault { return Note(fault, alert: true) }
        return port.hint.map { Note($0.title, detail: $0.detail) }
    }

    private var operation: AgentState.OperationSummary? {
        switch port.status {
        case let .working(kind, _, _), let .finished(kind):
            port.operations.first { $0.kind == kind }
        default: nil
        }
    }

    /// Keep the operator's next step visible even when the previous step succeeded.
    var rowStatus: String? {
        if let operation {
            switch operation.state {
            case .intervention: return operation.status
            case .failed: return operation.kind == .advanceSetup ? "Setup Failed" : "\(operation.kind.title) Failed"
            case .unconfirmed: return "Unconfirmed"
            case .complete, .running: break
            }
        }
        if let hint = port.hint, port.status != .waitingForPower { return hint.title }
        switch port.status {
        case .waitingForImage: return "Waiting for Image"
        case .dfuUnconfirmed: return "DFU Unconfirmed"
        case .supplying: return output
        default: return nil
        }
    }

    var powerStatus: String? {
        switch powerMark {
        case let .fault(reason): reason
        case .waiting: "Waiting for power"
        case .off: nil
        default: rowStatus
        }
    }

    var policyLabel: String? {
        switch port.powerPolicy.mode {
        case .automatic, .supply: nil
        case .limit, .priority: port.powerPolicy.title
        }
    }

    var agreement: String? {
        if let alternateSource { return alternateSource }
        if port.powerPolicy.mode == .supply { return port.powerPolicy.title }
        return port.power.map { voltageAndCurrent($0.millivolts, $0.milliamps) }
    }

    var mark: Mark {
        switch port.status {
        case .waitingForImage, .restarting, .enteringDfu: .progress(nil)
        case .dfuUnconfirmed: .unconfirmed
        case let .working(_, percent, _):
            operation?.state == .intervention ? .intervention :
                .progress(percent.flatMap { $0 > 0 ? Double($0) / 100 : nil })
        case .finished: operation?.mark ?? .none
        default: .none
        }
    }

    var activity: String? {
        switch port.status {
        case .waitingForImage: "Waiting for Image"
        case .restarting: "Restarting"
        case .enteringDfu: "Entering DFU"
        case .dfuUnconfirmed: "DFU Unconfirmed"
        case let .working(kind, percent, _):
            if let operation, operation.state == .intervention {
                operation.detail ?? operation.status
            } else if kind == .advanceSetup {
                "Advancing Setup"
            } else {
                (kind == .restore ? AgentState.StepKind.restore : .revive).working(percent: percent)
            }
        case .finished: operation?.headline
        default: nil
        }
    }

    var restoreTarget: RestoreTarget {
        RestoreTarget(port: port.number, generation: port.generation, ecid: port.ecid)
    }
}

enum PowerMark: Equatable {
    case on, supply, off, waiting, fault(String)
}

struct Note: Equatable {
    let text: String
    let detail: String?
    let alert: Bool

    init(_ text: String, detail: String? = nil, alert: Bool = false) {
        self.text = text
        self.detail = detail
        self.alert = alert
    }
}

enum Mark: Equatable {
    case none
    case progress(Double?)
    case complete, intervention, failed, unconfirmed
}

extension AgentState.OperationSummary {
    var headline: String {
        "\(kind.title) \(status.lowercased())"
    }

    var mark: Mark {
        switch state {
        case .running: .progress(nil)
        case .complete: .complete
        case .intervention: .intervention
        case .failed: .failed
        case .unconfirmed: .unconfirmed
        }
    }
}

extension AgentState.JobKind {
    var title: String {
        switch self {
        case .restore: "Restore"
        case .revive: "Revive"
        case .advanceSetup: "Advance Setup"
        }
    }
}

extension [Device] {
    var portCount: String {
        count == 1 ? "1 Port" : "\(count) Ports"
    }

    var powerCycle: AgentRequest? {
        guard count == 1, let device = first, device.port.occupied, device.port.powerCycle, let selections else { return nil }
        return .powerCycle(hubs: selections)
    }

    var powerOnTargets: [Device] {
        filter { !$0.port.enabled || (count == 1 && $0.port.fault != nil) }
    }

    var powerOnTitle: String {
        let retry = count == 1 && first?.port.enabled == true && first?.port.fault != nil
        let targets = powerOnTargets
        return count > 1 ? "Turn \(targets.portCount) On" : retry ? "Retry Power" : "Turn Power On"
    }

    /// Only retry a fault on its own. A group power-on skips enabled ports.
    func powerRequests(on: Bool) -> [AgentRequest] {
        var requests: [AgentRequest] = []
        for device in on ? powerOnTargets : filter(\.port.enabled) {
            guard device.port.switchable else { return [] }
            let policy = device.port.powerPolicy
            var supply: AgentState.SupplyProfile?
            if on, policy.mode == .supply {
                guard let mv = policy.millivolts, let ma = policy.milliamps else { return [] }
                supply = .init(millivolts: mv, milliamps: ma)
            }
            requests.append(.power(hub: device.serial, port: device.port.number, on: on, supply: supply))
        }
        return requests
    }

    /// Capture the hub session and port generation so replacements cannot inherit pending actions.
    var selections: [RestoreSelection]? {
        var hubs: [RestoreSelection] = []
        for device in self {
            guard let session = device.session else { return nil }
            if let index = hubs.firstIndex(where: { $0.hub == device.serial }) {
                hubs[index].targets.append(device.restoreTarget)
            } else {
                hubs.append(RestoreSelection(hub: device.serial, session: session, targets: [device.restoreTarget]))
            }
        }
        return hubs
    }
}

struct HubDevices: Identifiable, Equatable {
    let hub: AgentState.Hub
    let devices: [Device]

    var id: String {
        hub.serial
    }
}

extension AgentState {
    var hubDevices: [HubDevices] {
        hubs.map { hub in
            HubDevices(hub: hub, devices: hub.ports.map { port in
                let portSharing = sharing.ports.first { $0.hub == hub.serial && $0.port == port.number }
                let needs = missing.first { $0.id == port.needs }
                return Device(
                    hubTitle: hub.title,
                    hubSupply: hub.supply,
                    serial: hub.serial,
                    session: hub.session,
                    port: port,
                    job: port.job.flatMap { id in jobs.last { $0.id == id } },
                    sharing: portSharing,
                    needs: needs
                )
            })
        }
    }

    var devices: [Device] {
        hubDevices.flatMap(\.devices)
    }
}

struct DeviceActions {
    let restore: [RestoreSelection]?
    let dfu: [RestoreSelection]?
    let restart: [RestoreSelection]?
    let advanceSetup: [RestoreSelection]?

    init(_ rows: [Device]) {
        let devices = rows.filter { $0.isPresent && $0.port.powerPolicy.mode != .supply }
        func targets(
            _ eligible: (AgentState.Port) -> Bool,
            skipping satisfied: (AgentState.Port) -> Bool = { _ in false }
        ) -> [RestoreSelection]? {
            let targets = devices.filter { !$0.port.occupied || !satisfied($0.port) }
            guard !targets.isEmpty, targets.allSatisfy({ $0.port.occupied && eligible($0.port) }) else { return nil }
            return targets.selections
        }

        restore = targets(\.restore)
        restart = targets(\.restart)
        dfu = targets {
            $0.dfu == .enter
        } skipping: {
            $0.dfu == .complete
        }
        advanceSetup = targets {
            $0.advanceSetup != nil
        } skipping: {
            $0.advanceSetup == .complete
        }
    }
}

extension [RestoreSelection] {
    var targetCount: Int {
        reduce(0) { $0 + $1.targets.count }
    }
}

extension AgentState.RestorePlan {
    /// A catalog refresh or settings change must not change the confirmed restore.
    func request(latest: Bool) -> AgentRequest {
        let confirmed = devices.map { device in
            ConfirmedDevice(ecid: device.ecid, build: device.offer?.chosen(latest: latest)?.build)
        }
        return .restore(devices: confirmed, latest: latest, options: options)
    }

    /// Names the model only when one device is planned.
    var title: String {
        let subject = if devices.count > 1 {
            "\(devices.count) devices"
        } else if let device = devices.first?.device {
            "“\(Device.shortName(device))”"
        } else {
            "this device"
        }
        return "Restore \(subject) to factory settings?"
    }
}

extension AgentState.PortPower {
    var quantity: String {
        switch agreement {
        case .pd: "PD Contract"
        case .typeC: "Advertised Power"
        case .supply: "Setpoint"
        }
    }

    var reading: String {
        if agreement == .supply { return voltageAndCurrent(millivolts, milliamps) }
        return profile(millivolts: millivolts, milliamps: milliamps)
    }
}

extension AgentState.SupplyProfile {
    var reading: String {
        profile(millivolts: millivolts, milliamps: milliamps)
    }
}

/// Such as "15 V 3 A (45 W)".
private func profile(millivolts: Int, milliamps: Int) -> String {
    let watts = scaled(millivolts * milliamps, by: 1_000_000)
    return "\(voltageAndCurrent(millivolts, milliamps)) (\(watts) W)"
}

nonisolated func voltageAndCurrent(_ millivolts: Int, _ milliamps: Int) -> String {
    "\(scaled(millivolts, by: 1000)) V \(amps(milliamps))"
}

nonisolated func amps(_ milliamps: Int) -> String {
    (1 ..< 1000).contains(milliamps) ? "\(milliamps) mA" : "\(scaled(milliamps, by: 1000)) A"
}

nonisolated func scaled(_ value: Int, by divisor: Int) -> String {
    (Decimal(value) / Decimal(divisor))
        .formatted(.number.grouping(.never).precision(.fractionLength(0 ... 6)))
}

/// Rounded for a list, where `reading` gives the exact agreement.
func watts(_ milliwatts: Int) -> String {
    "\(scaled((milliwatts + 50) / 100, by: 10)) W"
}

func wholeWatts(_ milliwatts: Int) -> Int {
    (milliwatts + 500) / 1000
}
