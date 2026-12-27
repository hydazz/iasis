import Foundation

extension AgentState {
    /// The agent's example from `crates/api/fixtures`: a busy five-port hub, a hub per
    /// status, an unreadable hub and one waiting for a firmware update.
    static var preview: AgentState {
        let file = URL(filePath: #filePath)
            .deletingLastPathComponent()
            .appending(path: "../../../../crates/api/fixtures/state.json")
            .standardized
        let reply = try? AgentReply(line: Data(#"{"state":"#.utf8) + Data(contentsOf: file) + Data("}".utf8))
        guard case let .state(state) = reply else { fatalError("Couldn't read \(file.path)") }
        return state
    }
}

extension DeviceBrowser {
    /// A browser on the example state, narrowed by `change`.
    static func preview(_ change: (inout AgentState) -> Void = { _ in }) -> DeviceBrowser {
        var state = AgentState.preview
        change(&state)
        let model = AgentModel(agent: PreviewAgent(state: state))
        model.start()
        return DeviceBrowser(model: model)
    }
}

/// Reports one state and refuses requests.
private nonisolated struct PreviewAgent: AgentService {
    /// Holding the continuation keeps the stream open, as a running agent does between changes.
    private let stream = AsyncThrowingStream.makeStream(of: AgentState.self)

    init(state: AgentState) {
        stream.continuation.yield(state)
    }

    func states() -> AsyncThrowingStream<AgentState, any Error> {
        stream.stream
    }

    func send(_: AgentRequest) async throws {
        throw AgentError.unavailable
    }

    func catalog() async throws -> [AgentState.CatalogModel] {
        []
    }

    func releases(of _: String) async throws -> [AgentState.Release] {
        []
    }

    func plan(_: [RestoreSelection], operation _: DeviceOperation, instruction _: @MainActor @Sendable (String) -> Void) async throws -> AgentReply {
        throw AgentError.unavailable
    }

    func exportSupervision(password _: String) async throws -> String {
        throw AgentError.unavailable
    }

    nonisolated func timeline(hub _: String, port _: Int, samples _: Bool) -> AsyncThrowingStream<Timeline, any Error> {
        AsyncThrowingStream { _ in }
    }

    func report() async throws -> String {
        throw AgentError.unavailable
    }

    func importImage(_: URL, progress _: @escaping @Sendable (Int64) -> Void) async throws {
        throw AgentError.unavailable
    }
}
