import Observation
import SwiftUI

@Observable
final class DeviceBrowser {
    let model: AgentModel
    private(set) var selectedHub: String?
    var selection = Set<Device.ID>() {
        didSet {
            if !selection.isEmpty { selectedHub = nil }
        }
    }

    var showsDetails = true
    var portToReveal: Device.ID?
    var software: (plan: AgentState.RestorePlan, choice: AgentState.SoftwareChoice)?
    var restorePrompt: RestorePrompt?
    /// The port whose label is being edited.
    var labelledPort: Device?
    var label = ""
    private(set) var preparation: String?
    @ObservationIgnored private var planning: Task<Void, Never>?

    init(model: AgentModel) {
        self.model = model
    }

    func openHub(_ serial: String) {
        selection.removeAll()
        selectedHub = serial
        showsDetails = true
    }

    func retainHubs(_ serials: [String]) {
        if let selectedHub, !serials.contains(selectedHub) { self.selectedHub = nil }
    }

    func openDevice(_ id: Device.ID) {
        selection = [id]
        showsDetails = true
        portToReveal = id
    }

    func editLabel(of device: Device) {
        label = device.port.label ?? ""
        labelledPort = device
    }

    func openJob(_ job: AgentState.RecordedJob) {
        model.jobToReveal = job.id
    }

    func begin(_ operation: DeviceOperation, on restore: [RestoreSelection]?) {
        guard let restore, model.state != nil, software == nil, restorePrompt == nil, planning == nil else { return }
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
                    if let choice = plan.software {
                        software = (plan, choice)
                    } else {
                        restorePrompt = .restore(plan, latest: false)
                    }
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

    func devices(in ids: Set<Device.ID>) -> [Device] {
        let devices = model.state?.devices.filter { ids.contains($0.id) } ?? []
        return devices.count == ids.count ? devices : []
    }
}

enum RestorePrompt {
    case restore(AgentState.RestorePlan, latest: Bool)
    case failure(String)

    var title: String {
        switch self {
        case .failure: "Preparation Failed"
        case let .restore(confirmation, _): confirmation.title
        }
    }

    var message: String {
        switch self {
        case let .failure(reason): reason
        case .restore: "This erases all data and can't be undone."
        }
    }
}

extension FocusedValues {
    @Entry var detailsVisibility: Binding<Bool>?
    @Entry var deviceBrowser: DeviceBrowser?
}
