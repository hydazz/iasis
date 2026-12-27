import AppKit
import Observation
import OSLog
import ServiceManagement

@Observable
final class AgentModel {
    var jobToReveal: UInt64?

    /// Keep the full snapshot for device actions. Other windows observe just their
    /// inputs so a new meter reading doesn't invalidate them.
    private(set) var state: AgentState? {
        didSet {
            images = state?.images
            jobs = state?.jobs
            hubTitles = Dictionary(uniqueKeysWithValues: (state?.hubs ?? []).map { ($0.serial, $0.title) })
            restoreSettings = state?.restoreSettings
            supervision = state?.supervision
            sharing = state?.sharing
            overall = state?.overall ?? .offline
        }
    }

    private(set) var images: AgentState.ImageStore?
    private(set) var jobs: [AgentState.RecordedJob]?
    private(set) var hubTitles: [String: String] = [:]
    private(set) var restoreSettings: AgentState.RestoreSettings?
    private(set) var supervision: AgentState.Supervision?
    private(set) var sharing: AgentState.Sharing?
    private(set) var overall: AgentState.Overall = .offline

    private(set) var connectionProblem: String?
    private(set) var registrationProblem: String?
    private(set) var importing: Importing?
    private(set) var sharingApproval: SharingApproval?
    private let agent: any AgentService
    private let agentService: (any HelperService)?
    private let sharingService: (any HelperService)?
    private var registeringAgent = false
    private var updatingSharingService = false
    @ObservationIgnored private var watching: Task<Void, Never>?

    init(agent: any AgentService, agentService: (any HelperService)? = nil, sharingService: (any HelperService)? = nil) {
        self.agent = agent
        self.agentService = agentService
        self.sharingService = sharingService
    }

    deinit {
        watching?.cancel()
    }

    func start() {
        guard watching == nil else { return }
        registerAgent()
        watching = Task { [weak self, agent] in
            while !Task.isCancelled {
                do {
                    for try await state in agent.states() {
                        self?.receive(state)
                    }
                } catch {
                    let problem = error is DecodingError ? String(describing: error) : error.localizedDescription
                    if let self, connectionProblem != problem {
                        connectionProblem = problem
                        Log.agent.debug("Couldn't read agent status. \(problem)")
                    }
                }
                self?.state = nil
                self?.sharingApproval = nil
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    private func receive(_ state: AgentState) {
        connectionProblem = nil
        let sharingChanged = self.state?.sharing.enabled != state.sharing.enabled
        self.state = state
        if sharingChanged {
            refreshSharingApproval()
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
        guard sharing?.enabled == true, let sharingService else {
            sharingApproval = nil
            return
        }
        guard !updatingSharingService else { return }
        updatingSharingService = true
        Task {
            defer { updatingSharingService = false }
            guard sharing?.enabled == true else { return }
            let failure: String?
            do {
                try await sharingService.reconcileRegistration()
                failure = nil
            } catch {
                failure = error.localizedDescription
            }
            guard sharing?.enabled == true else { return }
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
        return jobs?.contains { $0.finishedAt == nil }
    }

    func updateFirmware(of hub: String, to offer: AgentState.FirmwareUpdate) {
        guard !updating.contains(hub), state?.hubs.first(where: { $0.serial == hub })?.update == offer else { return }
        perform([.update(hub: hub, bytes: nil)])
    }

    func importImages(_ files: [URL]) {
        guard files.allSatisfy({ $0.isFileURL && $0.pathExtension.lowercased() == "ipsw" }) else {
            report(AgentError.refused("Choose IPSW files to import."))
            return
        }
        Task {
            guard importing == nil else { return }
            defer { importing = nil }
            for file in files {
                let access = file.startAccessingSecurityScopedResource()
                defer { if access { file.stopAccessingSecurityScopedResource() } }
                do {
                    importing = try Importing(file: file)
                    try await agent.importImage(file) { sent in
                        Task { @MainActor in
                            if self.importing?.name == file.lastPathComponent { self.importing?.sent = sent }
                        }
                    }
                } catch {
                    report(error)
                }
            }
        }
    }

    func timeline(hub: String, port: Int, samples: Bool) -> AsyncThrowingStream<Timeline, any Error> {
        agent.timeline(hub: hub, port: port, samples: samples)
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
        let window = NSApp?.keyWindow
        do {
            try await agent.send(request)
            return true
        } catch {
            report(error, in: window)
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

    func report(_ error: any Error, in window: NSWindow? = nil) {
        Log.agent.error("Action failed. \(error.localizedDescription)")
        let alert = NSAlert()
        if case let AgentError.skipped(result) = error {
            alert.messageText = result.jobs.isEmpty ? "Nothing to Restore" : "Some Devices Skipped"
        } else {
            alert.messageText = "Action Failed"
        }
        alert.informativeText = error.localizedDescription
        // A modal loop stops delivery to the other windows, including live timelines.
        if let parent = window.flatMap({ $0.isVisible ? $0 : nil }) ?? NSApp.keyWindow ?? NSApp.mainWindow
            ?? NSApp.orderedWindows.first(where: \.canBecomeMain)
        {
            alert.beginSheetModal(for: parent, completionHandler: nil)
        } else {
            // A menu bar action may have no window.
            NSApp.activate()
            alert.runModal()
        }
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
