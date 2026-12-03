import Foundation

struct Device: Identifiable, Equatable {
    struct ID: Hashable {
        let hub: String
        let port: Int
    }

    let hubTitle: String
    let serial: String
    let session: UInt32?
    let port: AgentState.Port
    let sharing: AgentState.Sharing.Port?
    let sharingEnabled: Bool
    var needs: AgentState.Prerequisite?

    var id: ID {
        ID(hub: serial, port: port.number)
    }

    var sharesInternet: Bool {
        sharing?.active == true
    }

    var run: AgentState.OperationRun? {
        port.run
    }

    /// During a restart the agent retains the identity while the port is unoccupied.
    var isPresent: Bool {
        port.enabled && (port.occupied || port.device != nil)
    }

    var name: String {
        if !port.enabled {
            "Off"
        } else if let device = port.device {
            device
        } else if !port.occupied {
            "Empty"
        } else if port.hint == .identifying {
            "Identifying…"
        } else {
            "Unknown Device"
        }
    }

    var shortName: String {
        name.components(separatedBy: " (").first ?? name
    }

    var symbol: String? {
        port.device.map(DeviceSymbol.kind)
    }

    var state: String? {
        switch port.mode {
        case .dfu, .kisDfu: "DFU"
        case .portDfu: "Port DFU"
        case .recovery: "Recovery"
        case .kis: "Debug USB"
        case .restore: "Restore"
        case .booted: "Booted"
        case nil: nil
        }
    }

    /// Matches the hexadecimal ECID shown in Apple Configurator.
    var ecid: String? {
        port.ecid.flatMap { UInt64($0, radix: 16) }.map { "0x" + String($0, radix: 16, uppercase: true) }
    }

    var note: Note? {
        if let attention {
            return attention
        }
        guard port.hint == nil, run?.inProgress != true, port.mode != .booted, let state else { return nil }
        return Note(state)
    }

    var attention: Note? {
        if let fault = port.fault {
            return Note(fault, alert: true)
        }
        return port.hint.flatMap { Note($0, run: run) }
    }

    var mark: Mark {
        if let run {
            return run.mark(waitingForImage: port.awaiting != nil)
        }
        switch port.job?.phase {
        case .preparing, .running: return .progress(nil)
        case .failed: return .failed
        case .unconfirmed: return .unconfirmed
        case .reported, nil: return .none
        }
    }

    var activity: String? {
        if let run, let activity = run.activity {
            return activity
        }
        return port.job.flatMap { $0.phase.title(for: $0.operation) }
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

    init?(_ hint: AgentState.Hint, run: AgentState.OperationRun?) {
        switch hint {
        case .identifying:
            return nil
        case .restarting:
            self.init("Restarting")
        case .enteringDfu:
            self.init("Entering DFU")
        case .dfuNotConfirmed:
            self.init("DFU Not Confirmed", detail: "The host hasn't detected the device in DFU. Check the data cable and DFU port, or put the device in DFU manually.")
        case .waitingForImage:
            self.init("Waiting for Image", detail: "Installation starts when the image finishes downloading.")
        case .continueOnDevice:
            self.init("Continue on Device", detail: run?.steps.first { $0.state == .onDevice }?.error)
        case .waitingForPower:
            self.init("Waiting for Power", detail: "Disconnect some devices or give the hub more power. If a supply is already connected, use one with a higher power rating.")
        case .unlock:
            self.init("Unlock to Identify Device")
        case .notDfuPort:
            self.init("Not the DFU Port", detail: "Connect the cable to the Mac's DFU port to enter DFU or restore.")
        }
    }
}

enum Mark: Equatable {
    case none
    case progress(Double?)
    case failed
    case unconfirmed
}

extension AgentState.RestorePhase {
    func title(for operation: AgentState.Operation) -> String? {
        switch self {
        case .preparing: "Preparing"
        case .running: operation.running
        case .reported: nil
        case .failed: "\(operation.title) Failed"
        case .unconfirmed: "\(operation.title) Outcome Unknown"
        }
    }
}

extension [Device] {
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
    let title: String
    let devices: [Device]

    var id: String {
        hub.serial
    }
}

extension AgentState {
    var hubDevices: [HubDevices] {
        hubs.map { hub in
            let title = title(for: hub)
            return HubDevices(hub: hub, title: title, devices: hub.ports.map { port in
                let portSharing = sharing.ports.first { $0.hub == hub.serial && $0.port == port.number }
                let needs = missing.first { $0.id == port.needs }
                return Device(
                    hubTitle: title,
                    serial: hub.serial,
                    session: hub.session,
                    port: port,
                    sharing: portSharing,
                    sharingEnabled: sharing.enabled,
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
    var advanceSetup: [RestoreSelection] = []
    var restore: RestoreConfirmation?

    init() {}

    init(_ rows: [Device], setup: SetupOptions) {
        let devices = rows.filter(\.isPresent)
        guard !devices.isEmpty, devices.allSatisfy(\.port.occupied) else { return }
        if let hubs = devices.selections, devices.allSatisfy(\.port.reboot) {
            restart = [.reboot(hubs: hubs)]
        }
        let enteringDfu = devices.filter { $0.port.mode != .dfu && $0.port.mode != .kisDfu }
        if !enteringDfu.isEmpty, enteringDfu.allSatisfy(\.port.dfu), let hubs = enteringDfu.selections {
            dfu = [.dfu(hubs: hubs)]
        }
        // Leave out devices that already have everything the settings request.
        if devices.allSatisfy({ $0.port.advanceSetup != nil }) {
            advanceSetup = devices.filter { device in
                device.port.advanceSetup?.contains(where: setup.steps.contains) == true
            }.selections ?? []
        }
        restore = RestoreConfirmation(devices)
    }
}

struct RestoreConfirmation: Equatable {
    struct Choice: Equatable, Identifiable {
        let title: String
        let latest: Bool

        var id: String {
            title
        }
    }

    let devices: [Device]
    let hubs: [RestoreSelection]
    var planned: [AgentState.Planned] = []

    init?(_ devices: [Device]) {
        guard !devices.isEmpty,
              devices.allSatisfy({ $0.port.occupied && $0.port.restore }),
              let hubs = devices.selections
        else { return nil }
        self.devices = devices
        self.hubs = hubs
    }

    var title: String {
        let subject = devices.count == 1 ? devices[0].shortName : "\(devices.count) Devices"
        return blocked ? "Cannot Restore \(subject)" : "Restore \(subject)?"
    }

    var message: String {
        let summary = blocked
            ? "Iasis needs a compatible image for each selected device."
            : "Restoring erases all data on \(devices.count == 1 ? "this device" : "these devices") and reinstalls the system software."
        return ([summary, ""] + devices.map(line)).joined(separator: "\n")
    }

    var choices: [Choice] {
        guard !blocked else { return [] }
        let newer = devices.compactMap(offer).filter { $0.newer != nil }
        guard !newer.isEmpty else {
            return [Choice(title: "Restore", latest: false)]
        }
        let latest = Set(newer.compactMap(\.latest?.title))
        let held = Set(newer.compactMap(\.held?.title))
        return [
            Choice(
                title: latest.count == 1 ? "Download \(latest.first ?? "") and Restore" : "Download Latest and Restore",
                latest: true
            ),
            Choice(
                title: held.count == 1 ? "Restore with \(held.first ?? "")" : "Restore with Local Images",
                latest: false
            ),
        ]
    }

    private func offer(for device: Device) -> AgentState.Offer? {
        planned.first { $0.hub == device.serial && $0.port == device.port.number }?.offer
    }

    private var blocked: Bool {
        devices.compactMap(offer).contains { $0.held == nil && $0.latest == nil }
    }

    private func line(for device: Device) -> String {
        let place = "\(device.hubTitle), Port \(device.port.number): \(device.name)"
        // The agent can identify an unknown model after entering DFU.
        guard let offer = offer(for: device) else { return place }
        let size = { (release: AgentState.Release) in release.bytes.formatted(.byteCount(style: .file)) }
        switch (offer.held, offer.latest) {
        case let (held?, latest?) where offer.newer != nil:
            return "\(place) · \(held.title) on this Mac, \(latest.title) available (\(size(latest)))"
        case let (held?, latest):
            return "\(place) · \(held.title)\(latest == nil ? ", newer releases not checked" : "")"
        case let (nil, latest?):
            return "\(place) · \(latest.title), \(size(latest)) to download"
        case (nil, nil):
            return "\(place) · \(offer.problem ?? "No compatible image available")"
        }
    }
}

extension AgentState.PortPower {
    var reading: String {
        let volts = scaled(millivolts, by: 1000)
        let current = (1 ..< 1000).contains(milliamps) ? "\(milliamps) mA" : "\(scaled(milliamps, by: 1000)) A"
        let watts = scaled(millivolts * milliamps, by: 1_000_000)
        return "\(source == .pd ? "" : "USB ")\(volts) V \(current) (\(watts) W)"
    }
}

private func scaled(_ value: Int, by divisor: Int) -> String {
    (Decimal(value) / Decimal(divisor))
        .formatted(.number.grouping(.never).precision(.fractionLength(0 ... 6)))
}

func wholeWatts(_ milliwatts: Int) -> Int {
    (milliwatts + 500) / 1000
}
