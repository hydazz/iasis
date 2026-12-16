import Observation
import SwiftUI

@Observable
final class DeviceBrowser {
    let model: AgentModel
    var selection = Set<Device.ID>()
    var showsDetails = true
    var portToReveal: Device.ID?
    var showsAllJobs = true
    var jobToReveal: UInt64?
    var restorePrompt: RestorePrompt?
    @ObservationIgnored private var planning: Task<Void, Never>?

    init(model: AgentModel) {
        self.model = model
    }

    /// The jobs that install an image on a selection.
    enum Operation {
        case restore, revive
    }

    func openDevice(_ id: Device.ID) {
        selection = [id]
        showsDetails = true
        portToReveal = id
    }

    func openJob(_ job: AgentState.RecordedJob) {
        if job.kind != .restore { showsAllJobs = true }
        jobToReveal = job.id
    }

    func begin(_ operation: Operation, on restore: [RestoreSelection]?, showDevices: () -> Void = {}) {
        guard let restore, let state = model.state else { return }
        // Name each hub only when there's more than one.
        let warnings = state.hubs.compactMap { hub -> String? in
            guard restore.contains(where: { $0.hub == hub.serial }), hub.shortage == .limit else { return nil }
            let warning = "Power limit reached."
            return state.hubs.count > 1 ? "\(hub.title)\n\(warning)" : warning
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

    func proceed(with operation: Operation, on restore: [RestoreSelection]) {
        if operation == .revive {
            model.perform([.revive(hubs: restore, latest: false)])
            return
        }
        planning = Task {
            defer { planning = nil }
            guard let plan = await model.plan(restore), !plan.devices.isEmpty else { return }
            restorePrompt = .restore(RestoreConfirmation(planned: plan.devices, skipped: plan.skipped))
        }
    }

    var selected: [Device] {
        devices(in: selection)
    }

    var inspected: Device? {
        let selected = selected
        return selected.count == 1 ? selected.first : nil
    }

    var actions: DeviceActions {
        DeviceActions(selected)
    }

    func devices(in ids: Set<Device.ID>) -> [Device] {
        let devices = model.state?.devices.filter { ids.contains($0.id) } ?? []
        return devices.count == ids.count ? devices : []
    }
}

enum RestorePrompt {
    case power(String, DeviceBrowser.Operation, [RestoreSelection])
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
