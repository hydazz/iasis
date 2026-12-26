import Foundation

struct Device: Identifiable, Equatable {
    struct ID: Codable, Hashable {
        let hub: String, port: Int
    }

    let serial: String
    let session: UInt32?
    let port: AgentState.Port
    let job: AgentState.RecordedJob?
    var needs: AgentState.Prerequisite?

    var id: ID {
        ID(hub: serial, port: port.number)
    }

    /// The agent's wording for the port.
    var display: AgentState.PortDisplay {
        port.display
    }

    /// USB can stay connected with power off. A restart can retain a name without USB.
    var isPresent: Bool {
        port.usbDevice != nil || (port.enabled && (port.occupied || port.device != nil))
    }

    var name: String? {
        display.name?.text
    }

    static func shortName(_ name: String) -> String {
        name.components(separatedBy: " (").first ?? name
    }

    /// Anything attached has a symbol. A device the agent hasn't identified gets the unknown one.
    var symbol: String? {
        name == nil ? nil : port.kind.map(DeviceSymbol.kind) ?? DeviceSymbol.unknown
    }

    var mark: Mark {
        guard let activity = display.activity else { return .none }
        return switch activity.kind {
        case .progress: .progress(activity.percent.map { Double($0) / 100 })
        case .complete: .complete
        case .intervention: .intervention
        case .failed: .failed
        case .unconfirmed: .unconfirmed
        }
    }

    var restoreTarget: RestoreTarget {
        RestoreTarget(port: port.number, generation: port.generation, ecid: port.ecid)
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
                Device(
                    serial: hub.serial,
                    session: hub.session,
                    port: port,
                    job: port.job.flatMap { id in jobs.last { $0.id == id } },
                    needs: missing.first { $0.id == port.needs }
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
