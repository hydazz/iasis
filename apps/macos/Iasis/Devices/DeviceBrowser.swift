import Observation
import SwiftUI

@Observable
final class DeviceBrowser {
    let model: AgentModel
    var selection = Set<Device.ID>()
    var showsInspector = true
    var portToReveal: Device.ID?
    var restorePrompt: RestorePrompt?
    @ObservationIgnored private var planning: Task<Void, Never>?

    init(model: AgentModel) {
        self.model = model
    }

    func openDevice(_ id: Device.ID) {
        selection = [id]
        showsInspector = true
        portToReveal = id
    }

    func begin(_ operation: AgentState.Operation, on restore: [RestoreSelection]?, showDevices: () -> Void = {}) {
        guard let restore, let state = model.state else { return }
        let warnings = state.hubs.compactMap { hub -> String? in
            guard restore.contains(where: { $0.hub == hub.serial }), let warning = hub.restorePowerWarning else { return nil }
            return "\(state.title(for: hub))\n\(warning)"
        }
        if operation == .restore || !warnings.isEmpty {
            showDevices()
            guard restorePrompt == nil, planning == nil else { return }
        }
        if warnings.isEmpty {
            proceed(with: operation, on: restore)
        } else {
            restorePrompt = .power(warnings.joined(separator: "\n\n"), operation, restore)
        }
    }

    func proceed(with operation: AgentState.Operation, on restore: [RestoreSelection]) {
        if operation == .revive {
            model.perform([.revive(hubs: restore, latest: false)])
            return
        }
        planning = Task {
            defer { planning = nil }
            guard let planned = await model.plan(restore) else { return }
            let name = planned.first.flatMap { first in
                model.state?.devices.first { $0.port.ecid == first.ecid }?.shortName
            }
            restorePrompt = .restore(RestoreConfirmation(planned: planned, deviceName: name))
        }
    }

    var selected: [Device] {
        devices(in: selection)
    }

    var lacking: AgentState.Prerequisite? {
        selected.lazy.compactMap(\.needs).first
    }

    var inspected: Device? {
        let selected = selected
        return selected.count == 1 ? selected.first : nil
    }

    var actions: DeviceActions {
        model.actions(for: selected)
    }

    func devices(in ids: Set<Device.ID>) -> [Device] {
        let devices = model.state?.devices.filter { ids.contains($0.id) } ?? []
        return devices.count == ids.count ? devices : []
    }
}

enum RestorePrompt {
    case power(String, AgentState.Operation, [RestoreSelection])
    case restore(RestoreConfirmation)

    var title: String {
        switch self {
        case .power: "Check Hub Power"
        case let .restore(confirmation): confirmation.title
        }
    }

    var message: String {
        switch self {
        case let .power(warning, _, _): warning
        case let .restore(confirmation): confirmation.message
        }
    }
}

extension FocusedValues {
    @Entry var deviceBrowser: DeviceBrowser?
}
