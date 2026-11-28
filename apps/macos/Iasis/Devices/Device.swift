import Foundation

/// One port of one hub and what is on it, as every view shows it.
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
    /// The host shares its internet connection over USB.
    let sharingEnabled: Bool
    /// What the host lacks for this device's restore.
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

    /// A device is on the port, or the port holds one while it restarts.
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

    /// The name without its qualifiers: MacBook Air, not MacBook Air (M1, 2020).
    var shortName: String {
        name.components(separatedBy: " (").first ?? name
    }

    var symbol: String? {
        port.device.map(DeviceSymbol.kind)
    }

    /// The device's state as Apple Configurator names it.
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

    /// ECID as Apple Configurator shows it.
    var ecid: String? {
        port.ecid.flatMap { UInt64($0, radix: 16) }.map { "0x" + String($0, radix: 16, uppercase: true) }
    }

    /// What the row says beside the name: a fault, what the port waits for
    /// or the device needs, or a state other than booted. An operation shows
    /// its progress instead.
    var note: Note? {
        if let attention {
            return attention
        }
        guard port.hint == nil, run?.inProgress != true, port.mode != .booted, let state else { return nil }
        return Note(state)
    }

    /// A fault, or what the port waits for or the device needs.
    var attention: Note? {
        if let fault = port.fault {
            return Note(fault, alert: true)
        }
        return port.hint.flatMap { Note($0, run: run) }
    }

    /// The trailing mark: an operation's progress, or how it ended short of
    /// success.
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

    /// The operation in words, for menus and accessibility.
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

/// A short state beside a device's name, and what to do about it.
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
            self.init("DFU Not Confirmed", detail: "No host saw the device in DFU. Check the cable, or use the device’s own DFU procedure.")
        case .waitingForImage:
            self.init("Waiting for Image", detail: "The restore starts once its image has downloaded.")
        case .continueOnDevice:
            self.init("Continue on Device", detail: run?.steps.first { $0.state == .onDevice }?.error)
        case .waitingForPower:
            self.init("Waiting for Power", detail: "The hub can’t power this port yet. Check its power supply and what the other ports take.")
        case .unlock:
            self.init("Unlock for USB Access", detail: "Unlock the device and allow the accessory if prompted. If it still doesn’t appear, reconnect the cable while it’s unlocked.")
        case .notDfuPort:
            self.init("Not the DFU Port", detail: "Connect the cable to the Mac’s DFU port to enter DFU or restore.")
        }
    }
}

/// An operation's mark at the end of its row.
enum Mark: Equatable {
    case none
    /// Under way, with the fraction done when it is known.
    case progress(Double?)
    case failed
    case unconfirmed
}

extension AgentState.RestorePhase {
    /// The hub's own restore, when no run here describes it.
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
    /// The devices' attachments by hub, as the agent checks them before it
    /// acts on them; nil when a device's hub has no session.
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

/// A hub and its five ports.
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

/// An action is available when it applies to the whole selection.
struct DeviceActions: Equatable {
    var dfu: [AgentRequest] = []
    var restart: [AgentRequest] = []
    var advanceSetup: [RestoreSelection] = []
    var restore: RestoreConfirmation?

    init() {}

    init(_ devices: [Device]) {
        guard !devices.isEmpty, devices.allSatisfy(\.port.occupied) else { return }
        if let hubs = devices.selections {
            if devices.allSatisfy(\.port.dfu) {
                dfu = [.dfu(hubs: hubs)]
            }
            if devices.allSatisfy(\.port.advanceSetup) {
                advanceSetup = hubs
            }
            if devices.allSatisfy(\.port.reboot) {
                restart = [.reboot(hubs: hubs)]
            }
        }
        restore = RestoreConfirmation(devices)
    }
}

/// An erase the user is asked to confirm: the attachments as shown, on any
/// number of hubs, and what the agent says each would be restored with.
struct RestoreConfirmation: Equatable {
    /// An available image choice for the selected devices.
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
        let erased = "All data on \(devices.count == 1 ? "this device" : "these devices") will be erased and the system software reinstalled."
        return ([erased, ""] + devices.map(line)).joined(separator: "\n")
    }

    /// Where an image in the store is older than the newest release, the
    /// choice between them. Otherwise the one way to go on, or none when a
    /// device has nothing to be restored with.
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
                title: latest.count == 1 ? "Download \(latest.first ?? "")" : "Download Latest",
                latest: true
            ),
            Choice(
                title: held.count == 1 ? "Use \(held.first ?? "")" : "Use Downloaded",
                latest: false
            ),
        ]
    }

    private func offer(for device: Device) -> AgentState.Offer? {
        planned.first { $0.hub == device.serial && $0.port == device.port.number }?.offer
    }

    /// A device has no image in the store and the catalog offers none.
    private var blocked: Bool {
        devices.compactMap(offer).contains { $0.held == nil && $0.latest == nil }
    }

    private func line(for device: Device) -> String {
        let place = "\(device.hubTitle), Port \(device.port.number): \(device.name)"
        // A device the agent has not identified gets its image once in DFU.
        guard let offer = offer(for: device) else { return place }
        let size = { (release: AgentState.Release) in release.bytes.formatted(.byteCount(style: .file)) }
        switch (offer.held, offer.latest) {
        case let (held?, latest?) where offer.newer != nil:
            return "\(place) · \(held.title) downloaded, \(latest.title) available (\(size(latest)))"
        case let (held?, latest):
            return "\(place) · \(held.title)\(latest == nil ? ", newer releases not checked" : "")"
        case let (nil, latest?):
            return "\(place) · \(latest.title), \(size(latest)) to download"
        case (nil, nil):
            return "\(place) · \(offer.problem ?? "No image restores this device")"
        }
    }
}

extension AgentState.PortPower {
    /// The PD contract, or the default USB allowance.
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
