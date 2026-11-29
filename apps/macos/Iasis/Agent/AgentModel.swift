import AppKit
import Observation
import OSLog

@Observable
final class AgentModel {
    private(set) var state: AgentState?
    private(set) var importing: Importing?
    private(set) var updating: Set<String> = []
    private let agent: any AgentService
    /// Only a packaged app can restart its agent.
    private let restartAgent: (() async -> Void)?
    private var restartedAgent = false
    private var watching: Task<Void, Never>?

    static let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""

    private let preferencesFile: URL
    private var savedPreferences: RestorePreferences

    init(agent: any AgentService, preferencesFile: URL = RestorePreferences.file, restartAgent: (() async -> Void)? = nil) {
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

    func restore(_ hubs: [RestoreSelection], latest: Bool) {
        perform([.restore(hubs: hubs, latest: latest, after: restorePreferences.afterErase)])
    }

    func start() {
        guard watching == nil else {
            return
        }
        watching = Task {
            while !Task.isCancelled {
                do {
                    for try await state in agent.states() {
                        if state.version != Self.version, await replaceAgent(running: state.version) {
                            break
                        }
                        self.state = state
                    }
                } catch is DecodingError {
                    // Local builds with the same version can have different wire formats.
                    if await !replaceAgent(running: "(incompatible build)") {
                        Log.agent.error("Couldn't read the agent's status report")
                    }
                } catch {
                    Log.agent.debug("Couldn't connect to the agent. \(error.localizedDescription)")
                }
                state = nil
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    /// An updated app can inherit the previous agent. Restart it once to avoid a relaunch loop.
    private func replaceAgent(running version: String) async -> Bool {
        guard let restartAgent, !restartedAgent else {
            return false
        }
        restartedAgent = true
        Log.agent.notice("Restarting agent \(version, privacy: .public) for app \(Self.version, privacy: .public)")
        await restartAgent()
        return true
    }

    func perform(_ requests: [AgentRequest]) {
        Task {
            for request in requests {
                guard await send(request) else { return }
            }
        }
    }

    func updateFirmware(of hub: String) {
        guard updating.insert(hub).inserted else { return }
        Task {
            await send(.update(hub: hub, bytes: nil))
            updating.remove(hub)
        }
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
        alert.messageText = "Action Failed"
        alert.informativeText = error.localizedDescription
        NSApp.activate()
        alert.runModal()
    }
}
