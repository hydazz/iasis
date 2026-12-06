import AppKit
import Observation
import OSLog
import ServiceManagement

@Observable
final class AgentModel {
    private(set) var state: AgentState?
    private(set) var connectionProblem: String?
    private(set) var importing: Importing?
    private(set) var sharingApproval: SharingApproval?
    private let agent: any AgentService
    private let sharingService: (any SharingService)?
    private var updatingSharingService = false
    /// Only a packaged app can restart its agent.
    private let restartAgent: (() async throws -> Void)?
    private var restartedAgent = false
    private var watching: Task<Void, Never>?

    private let preferencesFile: URL
    private var savedPreferences: RestorePreferences

    init(
        agent: any AgentService,
        preferencesFile: URL = RestorePreferences.file,
        sharingService: (any SharingService)? = nil,
        restartAgent: (() async throws -> Void)? = nil
    ) {
        self.preferencesFile = preferencesFile
        do {
            savedPreferences = try JSONDecoder().decode(RestorePreferences.self, from: Data(contentsOf: preferencesFile))
        } catch {
            if (error as? CocoaError)?.code != .fileReadNoSuchFile {
                Log.agent.error("Couldn't read restore settings. \(error.localizedDescription)")
            }
            savedPreferences = RestorePreferences()
        }
        self.agent = agent
        self.sharingService = sharingService
        self.restartAgent = restartAgent
    }

    var restorePreferences: RestorePreferences {
        get { savedPreferences }
        set {
            do {
                try newValue.save(to: preferencesFile)
                savedPreferences = newValue
            } catch {
                report(error)
            }
        }
    }

    func actions(for devices: [Device]) -> DeviceActions {
        DeviceActions(devices, setup: restorePreferences.setup)
    }

    func advanceSetup(_ hubs: [RestoreSelection]) {
        perform([.advanceSetup(hubs: hubs, setup: restorePreferences.setup)])
    }

    func restore(_ ecids: [String], latest: Bool) {
        perform([.restore(ecids: ecids, latest: latest, after: restorePreferences.afterErase)])
    }

    func start() {
        guard watching == nil else {
            return
        }
        watching = Task {
            while !Task.isCancelled {
                do {
                    for try await state in agent.states() {
                        if connectionProblem != nil {
                            connectionProblem = nil
                        }
                        restartedAgent = false
                        let sharingChanged = self.state?.sharing.enabled != state.sharing.enabled
                        self.state = state
                        if sharingChanged {
                            refreshSharingApproval()
                        }
                    }
                } catch AgentError.obsolete {
                    if !restartedAgent {
                        connectionProblem = AgentError.obsolete.localizedDescription
                    }
                    if let restartAgent, !restartedAgent {
                        restartedAgent = true
                        do {
                            try await restartAgent()
                        } catch {
                            connectionProblem = error.localizedDescription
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

    func refreshSharingApproval() {
        guard state?.sharing.enabled == true, let sharingService else {
            sharingApproval = nil
            return
        }
        guard !updatingSharingService else { return }
        guard sharingService.needsUpdate else {
            sharingApproval = SharingApproval(sharingService)
            return
        }
        updatingSharingService = true
        Task {
            defer { updatingSharingService = false }
            guard state?.sharing.enabled == true else { return }
            do {
                try await sharingService.update()
                if state?.sharing.enabled == true {
                    sharingApproval = SharingApproval(sharingService)
                }
            } catch {
                if state?.sharing.enabled == true {
                    sharingApproval = sharingService.status == .requiresApproval ? .required : .failed(error.localizedDescription)
                }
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
        return state?.jobs.contains(where: \.run.inProgress)
    }

    func updateFirmware(of hub: String) {
        guard !updating.contains(hub) else { return }
        perform([.update(hub: hub, bytes: nil)])
    }

    func importImage(_ file: URL) {
        guard importing == nil, let bytes = try? file.resourceValues(forKeys: [.fileSizeKey]).fileSize else {
            return
        }
        importing = Importing(name: file.lastPathComponent, bytes: Int64(bytes), sent: 0)
        Task {
            do {
                try await agent.importImage(file) { sent in
                    Task { @MainActor in self.importing?.sent = sent }
                }
            } catch {
                report(error)
            }
            importing = nil
        }
    }

    func catalog() async throws -> [AgentState.CatalogModel] {
        try await agent.catalog()
    }

    func releases(of model: String) async throws -> [AgentState.Release] {
        try await agent.releases(of: model)
    }

    /// Returns nil after presenting the error to the user.
    func plan(_ hubs: [RestoreSelection]) async -> [AgentState.Planned]? {
        do {
            return try await agent.plan(hubs)
        } catch {
            report(error)
            return nil
        }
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
        var name: String
        var bytes: Int64
        var sent: Int64

        var fraction: Double {
            bytes > 0 ? Double(sent) / Double(bytes) : 0
        }
    }

    private func report(_ error: any Error) {
        Log.agent.error("Action failed. \(error.localizedDescription)")
        let alert = NSAlert()
        if case AgentError.nothingToRestore = error {
            alert.messageText = "Nothing to Restore"
        } else {
            alert.messageText = "Action Failed"
        }
        alert.informativeText = error.localizedDescription
        NSApp.activate()
        alert.runModal()
    }
}
