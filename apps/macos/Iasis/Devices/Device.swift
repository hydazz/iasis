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
        switch port.status {
        case .off: "Off"
        case .identifying: "Identifying…"
        default: port.device ?? (port.occupied ? "Unknown Device" : "Empty")
        }
    }

    static func shortName(_ name: String) -> String {
        name.components(separatedBy: " (").first ?? name
    }

    /// Anything attached has a symbol. A device the agent hasn't identified gets the unknown one.
    var symbol: String? {
        isPresent ? port.kind.map(DeviceSymbol.kind) ?? DeviceSymbol.unknown : nil
    }

    var hasIdentity: Bool {
        port.mode != nil || port.system != nil || port.serial != nil || ecid != nil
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

    /// The wheel carries progress. A wait replaces it with the reason beside the name.
    var note: Note? {
        switch port.status {
        case .working:
            run?.steps.lazy.compactMap(\.prompt).first.map { Note($0.title, detail: $0.instruction) }
        case .waitingForImage, .restarting, .enteringDfu:
            nil
        case .finished:
            attention.map { Note($0.summary) }
        case .dfu, .recovery, .idle:
            // A booted device needs nothing, so it says nothing.
            port.mode == .booted ? nil : state.map { Note($0) }
        default:
            attention
        }
    }

    /// What the port is doing or needs. The inspector lists the Apple mode with the identity.
    var attention: Note? {
        switch port.status {
        case .off:
            port.fault.map { Note($0, alert: true) }
        case .empty, .identifying, .working, .dfu, .recovery, .idle:
            nil
        case .fault:
            Note(port.fault ?? "Fault", alert: true)
        case .waitingForImage:
            Note("Waiting for Image")
        case .restarting:
            Note("Restarting")
        case .enteringDfu:
            Note("Entering DFU")
        case .dfuUnconfirmed:
            Note("DFU Unconfirmed")
        case .continueOnDevice:
            Note(run?.installed == true ? "Restored · Continue on Device" : "Continue on Device", detail: run?.steps.first { $0.state == .onDevice }?.error)
        case let .finished(kind, outcome):
            run.map { kind.result(outcome, run: $0) }
        case .waitingForPower:
            Note("Waiting for Power")
        case .notDfuPort:
            Note("Not the DFU Port", detail: "Move the cable to the Mac's DFU port.")
        case .waitingForUsb, .waitingForDevice:
            Note(
                port.status == .waitingForUsb ? "Waiting for USB" : "Waiting for Device",
                detail: "Turn on or unlock the device so it can be identified."
            )
        }
    }

    var mark: Mark {
        switch port.status {
        case let .working(_, percent, _): note == nil ? .progress(percent.map { Double($0) / 100 }) : .none
        case .waitingForImage, .restarting, .enteringDfu: .progress(nil)
        case .finished(_, .failed): .failed
        case .finished(_, .unconfirmed): .unconfirmed
        default: .none
        }
    }

    /// What the mark stands for: the step under way, or a result to look at.
    var activity: String? {
        switch port.status {
        case let .working(step, percent, _):
            note == nil ? step.working(percent: percent) : nil
        case .waitingForImage, .restarting, .enteringDfu:
            attention?.text
        default:
            mark == .none ? nil : note?.text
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

    var summary: String {
        detail.map { "\(text) · \($0)" } ?? text
    }

    init(_ text: String, detail: String? = nil, alert: Bool = false) {
        self.text = text
        self.detail = detail
        self.alert = alert
    }
}

enum Mark: Equatable {
    case none
    case progress(Double?)
    case failed
    case unconfirmed
}

extension AgentState.JobKind {
    /// A finished job's result, with what it left undone or couldn't confirm.
    func result(_ outcome: AgentState.Outcome, run: AgentState.OperationRun) -> Note {
        let (done, title) = switch self {
        case .restore: ("Restored", "Restore")
        case .revive: ("Revived", "Revive")
        case .advanceSetup: ("Setup Incomplete", "Setup")
        }
        return switch outcome {
        case .succeeded: Note(self == .advanceSetup ? "Setup Steps Complete" : "\(title) Complete")
        case .partial: Note(done, detail: run.followUp)
        case .failed where run.steps.first?.state == .notStarted: Note("\(title) Did Not Start")
        case .failed: Note(run.steps.first?.erase?.status == .failed ? "Erase Failed" : "\(title) Failed")
        case .unconfirmed: Note("\(title) Unconfirmed")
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
            if devices.contains(where: \.port.restore) {
                restore = hubs
            }
            if devices.allSatisfy(\.port.restore) {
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
    var skipped: [String] = []

    /// Each device with the release the choice gives it, so the agent installs what was offered.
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

    var message: String {
        func describe(_ release: AgentState.Release) -> String {
            "\(release.os) \(release.version) (\(release.build))"
        }
        let several = Set(planned.map(\.hub)).count > 1
        var lines = ["This erases all data and can't be undone."]
        for device in planned {
            let place = [several ? device.hub : nil, "Port \(device.port)", device.device, device.ecid]
                .compactMap(\.self).joined(separator: " · ")
            let image: String = if let offer = device.offer, offer.newer, let local = offer.held, let latest = offer.latest {
                "Local \(describe(local)) · Latest \(describe(latest))"
            } else {
                device.offer?.chosen(latest: false).map(describe) ?? "Release to be determined"
            }
            lines.append(place + "\n" + image)
        }
        if !skipped.isEmpty {
            lines.append(skipped.joined(separator: "\n"))
        }
        return lines.joined(separator: "\n\n")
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
        let volts = scaled(millivolts, by: 1000)
        let current = (1 ..< 1000).contains(milliamps) ? "\(milliamps) mA" : "\(scaled(milliamps, by: 1000)) A"
        let watts = scaled(millivolts * milliamps, by: 1_000_000)
        return "\(agreement == .pd ? "" : "USB-C ")\(volts) V \(current) (\(watts) W)"
    }
}

private func scaled(_ value: Int, by divisor: Int) -> String {
    (Decimal(value) / Decimal(divisor))
        .formatted(.number.grouping(.never).precision(.fractionLength(0 ... 6)))
}

func wholeWatts(_ milliwatts: Int) -> Int {
    (milliwatts + 500) / 1000
}
