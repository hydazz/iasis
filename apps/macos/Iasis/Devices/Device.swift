import Foundation

struct Device: Identifiable, Equatable {
    struct ID: Hashable {
        // periphery:ignore - Only the synthesised Hashable conformance reads them.
        let hub: String, port: Int
    }

    let hubTitle: String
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
        if port.status == .identifying { return "Identifying…" }
        if isSupply { return "Power Supply" }
        return port.device ?? (port.occupied ? "Unknown Device" : nil)
    }

    /// The hub drives the port itself and doesn't look for a device.
    private var isSupply: Bool {
        port.occupied && port.powerPolicy.mode == .supply
    }

    /// What a supply is doing.
    var output: String? {
        switch port.status {
        case let .supplying(limiting): limiting ? "Limiting Current" : "Supplying Power"
        case .waitingForPower: isSupply ? "Waiting for Power" : nil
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

    /// The USB connection, such as `USB 3 (10 Gb/s) · Debug USB`.
    var usb: String? {
        guard let link = port.link?.title(mbps: port.linkMbps) else { return port.debugUsb ? "Debug USB" : nil }
        return port.debugUsb ? "\(link) · Debug USB" : link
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
    var powerCycle: AgentRequest? {
        guard count == 1, let device = first, device.port.occupied, device.port.powerCycle, let selections else { return nil }
        return .powerCycle(hubs: selections)
    }

    var retriesPower: Bool {
        count == 1 && first?.port.enabled == true && first?.port.fault != nil
    }

    /// Only retry a fault on its own. A group power-on skips enabled ports.
    func powerRequests(on: Bool) -> [AgentRequest] {
        var requests: [AgentRequest] = []
        for device in self where device.port.enabled != on || (on && retriesPower) {
            guard device.port.switchable else { return [] }
            requests.append(.power(hub: device.serial, port: device.port.number, on: on))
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

struct DeviceActions: Equatable {
    var dfu: [AgentRequest] = []
    var restart: [AgentRequest] = []
    var advanceSetup: [AgentRequest] = []
    var restore: [RestoreSelection]?
    var revive: [RestoreSelection]?

    init() {}

    init(_ rows: [Device]) {
        let devices = rows.filter(\.isPresent)
        guard !devices.isEmpty, devices.allSatisfy(\.port.occupied) else { return }
        if let hubs = devices.selections {
            if devices.allSatisfy(\.port.restore) {
                restore = hubs
                revive = hubs
            }
            if devices.allSatisfy(\.port.reboot) {
                restart = [.reboot(hubs: hubs)]
            }
        }
        let enteringDfu = devices.filter { $0.port.mode != .dfu }
        if !enteringDfu.isEmpty, enteringDfu.allSatisfy(\.port.dfu), let hubs = enteringDfu.selections {
            dfu = [.dfu(hubs: hubs)]
        }
        // Leave out devices that already have everything the restore settings ask for.
        if devices.allSatisfy({ $0.port.advanceSetup != nil }),
           let hubs = devices.filter({ $0.port.advanceSetup != .complete }).selections, !hubs.isEmpty
        {
            advanceSetup = [.advanceSetup(hubs: hubs)]
        }
    }
}

struct RestoreConfirmation {
    struct Choice: Equatable, Identifiable {
        let title: String
        let latest: Bool
        var id: Bool {
            latest
        }
    }

    let planned: [AgentState.Planned]
    static let message = "This erases all data and can't be undone."

    /// Pin each known build so a catalog refresh cannot change the selection.
    func devices(latest: Bool) -> [ConfirmedDevice] {
        planned.map { device in
            ConfirmedDevice(ecid: device.ecid, build: device.offer?.chosen(latest: latest)?.build)
        }
    }

    /// Names the model only when one device is planned.
    var title: String {
        let subject = if planned.count > 1 {
            "\(planned.count) devices"
        } else if let device = planned.first?.device {
            "“\(Device.shortName(device))”"
        } else {
            "this device"
        }
        return "Restore \(subject) to factory settings?"
    }

    var choices: [Choice] {
        guard planned.contains(where: { $0.offer?.newer == true }) else {
            return [Choice(title: "Restore", latest: false)]
        }
        return [
            Choice(title: "Restore with Latest Signed Releases", latest: true),
            Choice(title: "Prefer Local Images and Restore", latest: false),
        ]
    }
}

extension AgentState.PortPower {
    var reading: String {
        "\(agreement == .typeC ? "USB-C " : "")\(profile(millivolts: millivolts, milliamps: milliamps))"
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
    return "\(scaled(millivolts, by: 1000)) V \(amps(milliamps)) (\(watts) W)"
}

func amps(_ milliamps: Int) -> String {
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
