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
    private(set) var preparation: String?
    @ObservationIgnored private var planning: Task<Void, Never>?

    init(model: AgentModel) {
        self.model = model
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

    func begin(_ operation: DeviceOperation, on restore: [RestoreSelection]?, showDevices: () -> Void = {}) {
        guard let restore, let state = model.state else { return }
        // Name each hub only when there's more than one.
        let warnings = state.hubs.compactMap { hub -> String? in
            guard restore.contains(where: { $0.hub == hub.serial }), hub.shortage == .limit else { return nil }
            let warning = "Power limit reached."
            return state.hubs.count > 1 ? "\(hub.title)\n\(warning)" : warning
        }
        showDevices()
        guard restorePrompt == nil, planning == nil else { return }
        if warnings.isEmpty {
            proceed(with: operation, on: restore)
        } else {
            restorePrompt = .power(warnings.joined(separator: "\n\n"), operation, restore)
        }
    }

    func proceed(with operation: DeviceOperation, on restore: [RestoreSelection]) {
        guard planning == nil else { return }
        planning = Task {
            let delay = Task {
                try await Task.sleep(for: .milliseconds(300))
                if preparation == nil { preparation = "" }
            }
            defer {
                delay.cancel()
                preparation = nil
                planning = nil
            }
            do {
                let result = try await model.plan(restore, operation: operation) { [weak self] message in
                    if !Task.isCancelled { self?.preparation = message }
                }
                try Task.checkCancellation()
                switch result {
                case let .plan(plan) where !plan.devices.isEmpty:
                    restorePrompt = .restore(RestoreConfirmation(planned: plan.devices))
                case let .prepared(hubs):
                    model.perform([.revive(hubs: hubs, latest: false)])
                default: throw AgentError.unavailable
                }
            } catch {
                if !Task.isCancelled { restorePrompt = .failure(error.localizedDescription) }
            }
        }
    }

    func cancelPreparation() {
        planning?.cancel()
        preparation = nil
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
    case power(String, DeviceOperation, [RestoreSelection])
    case restore(RestoreConfirmation)
    case failure(String)

    var title: String {
        switch self {
        case .failure: "Preparation Failed"
        case .power: "Check Hub Power"
        case let .restore(confirmation): confirmation.title
        }
    }

    var message: String {
        switch self {
        case let .failure(reason): reason
        case let .power(warning, _, _): warning
        case .restore: RestoreConfirmation.message
        }
    }
}

extension FocusedValues {
    @Entry var detailsVisibility: Binding<Bool>?
    @Entry var deviceBrowser: DeviceBrowser?
}
