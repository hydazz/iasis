import AppKit
import Observation
import OSLog
import ServiceManagement

@Observable
final class AgentModel {
    var showsAllJobs = true
    var jobToReveal: UInt64?

    private(set) var state: AgentState?
    private(set) var connectionProblem: String?
    private(set) var registrationProblem: String?
    private(set) var importing: Importing?
    private(set) var sharingApproval: SharingApproval?
    private let agent: any AgentService
    private let agentService: (any HelperService)?
    private let sharingService: (any HelperService)?
    private var registeringAgent = false
    private var updatingSharingService = false
    private var watching: Task<Void, Never>?

    init(agent: any AgentService, agentService: (any HelperService)? = nil, sharingService: (any HelperService)? = nil) {
        self.agent = agent
        self.agentService = agentService
        self.sharingService = sharingService
    }

    func start() {
        guard watching == nil else {
            return
        }
        registerAgent()
        watching = Task {
            while !Task.isCancelled {
                do {
                    for try await state in agent.states() {
                        if connectionProblem != nil {
                            connectionProblem = nil
                        }
                        let sharingChanged = self.state?.sharing.enabled != state.sharing.enabled
                        self.state = state
                        if sharingChanged {
                            refreshSharingApproval()
                        }
                    }
                } catch {
                    let problem = error is DecodingError ? String(describing: error) : error.localizedDescription
                    if connectionProblem != problem {
                        connectionProblem = problem
                        Log.agent.debug("Couldn't read agent status. \(problem)")
                    }
                }
                // Assigning observed properties redraws, even when the value is the same.
                if state != nil {
                    state = nil
                }
                if sharingApproval != nil {
                    sharingApproval = nil
                }
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    var agentNeedsApproval: Bool {
        !registeringAgent && agentService?.status == .requiresApproval
    }

    func registerAgent() {
        guard let agentService, !registeringAgent else { return }
        registeringAgent = true
        registrationProblem = nil
        Task {
            defer { registeringAgent = false }
            do {
                try await agentService.reconcileRegistration()
            } catch {
                Log.agent.error("Couldn't register the background agent. \(error.localizedDescription, privacy: .public)")
                registrationProblem = error.localizedDescription
            }
        }
    }

    func refreshSharingApproval() {
        guard state?.sharing.enabled == true, let sharingService else {
            sharingApproval = nil
            return
        }
        guard !updatingSharingService else { return }
        updatingSharingService = true
        Task {
            defer { updatingSharingService = false }
            guard state?.sharing.enabled == true else { return }
            let failure: String?
            do {
                try await sharingService.reconcileRegistration()
                failure = nil
            } catch {
                failure = error.localizedDescription
            }
            guard state?.sharing.enabled == true else { return }
            let approval = SharingApproval(status: sharingService.status, failure: failure)
            if sharingApproval != approval {
                sharingApproval = approval
            }
        }
    }

    func perform(_ requests: [AgentRequest]) {
        Task {
            for request in requests {
                guard await send(request) else { return }
            }
        }
    }

    var updating: Set<String> {
        Set(state?.updatingHubs ?? [])
    }

    var hasActiveWork: Bool? {
        if !updating.isEmpty {
            return true
        }
        return state?.jobs.contains { $0.finishedAt == nil }
    }

    func updateFirmware(of hub: String) {
        guard !updating.contains(hub) else { return }
        perform([.update(hub: hub, bytes: nil)])
    }

    func importImage(_ file: URL) {
        guard importing == nil else { return }
        do {
            importing = try Importing(file: file)
        } catch {
            report(error)
            return
        }
        Task {
            defer { importing = nil }
            do {
                try await agent.importImage(file) { sent in
                    Task { @MainActor in self.importing?.sent = sent }
                }
            } catch {
                report(error)
            }
        }
    }

    func timeline(hub: String, port: Int) -> AsyncThrowingStream<Timeline, any Error> {
        agent.timeline(hub: hub, port: port)
    }

    func catalog() async throws -> [AgentState.CatalogModel] {
        try await agent.catalog()
    }

    func releases(of model: String) async throws -> [AgentState.Release] {
        try await agent.releases(of: model)
    }

    func plan(_ hubs: [RestoreSelection], operation: DeviceOperation, instruction: @MainActor @Sendable (String) -> Void) async throws -> AgentReply {
        try await agent.plan(hubs, operation: operation, instruction: instruction)
    }

    /// Returns a base64-encoded PKCS #12 archive, or nil after presenting the error.
    func exportSupervision(password: String) async -> String? {
        do {
            return try await agent.exportSupervision(password: password)
        } catch {
            report(error)
            return nil
        }
    }

    func saveReport(to file: URL) {
        Task {
            do {
                try await Data(agent.report().utf8).write(to: file, options: .atomic)
            } catch {
                report(error)
            }
        }
    }

    @discardableResult
    func send(_ request: AgentRequest) async -> Bool {
        do {
            try await agent.send(request)
            return true
        } catch {
            report(error)
            return false
        }
    }

    struct Importing: Equatable {
        let name: String
        let bytes: Int64
        var sent: Int64 = 0

        init(file: URL) throws {
            guard let size = try file.resourceValues(forKeys: [.fileSizeKey]).fileSize else {
                throw CocoaError(.fileReadUnknown, userInfo: [NSURLErrorKey: file])
            }
            name = file.lastPathComponent
            bytes = Int64(size)
        }

        var fraction: Double {
            bytes > 0 ? Double(sent) / Double(bytes) : 0
        }
    }

    private func report(_ error: any Error) {
        Log.agent.error("Action failed. \(error.localizedDescription)")
        let alert = NSAlert()
        if case let AgentError.skipped(result) = error {
            alert.messageText = result.jobs.isEmpty ? "Nothing to Restore" : "Some Devices Skipped"
        } else {
            alert.messageText = "Action Failed"
        }
        alert.informativeText = error.localizedDescription
        NSApp.activate()
        alert.runModal()
    }
}

enum SharingApproval: Equatable {
    case required
    case failed(String)

    init?(status: SMAppService.Status, failure: String?) {
        switch status {
        case .requiresApproval: self = .required
        case .enabled where failure == nil: return nil
        default: self = .failed(failure ?? "macOS could not find the registered service.")
        }
    }
}
