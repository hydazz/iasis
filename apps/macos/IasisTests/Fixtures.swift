import Foundation
import Testing

nonisolated enum Fixtures {
    static func contract(_ name: String) throws -> Data {
        let fixtures = URL(filePath: #filePath)
            .deletingLastPathComponent()
            .appending(path: "../../../crates/api/fixtures")
            .standardized
        return try Data(contentsOf: fixtures.appending(path: name))
    }

    static var state: AgentState {
        get throws {
            guard case let .state(state) = try AgentReply(line: contract("bench.json")) else {
                throw AgentError.unavailable
            }
            return state
        }
    }
}

/// Allows time for the model's 2-second reconnect delay.
func waitUntil(_ done: () async -> Bool) async throws {
    for _ in 0 ..< 400 {
        if await done() {
            return
        }
        try await Task.sleep(for: .milliseconds(10))
    }
    Issue.record("the condition never held")
}

actor FakeAgent: AgentService {
    private var requests: [AgentRequest] = []
    private let stream = AsyncThrowingStream<AgentState, any Error>.makeStream()

    init(reports: [AgentState]) {
        for report in reports {
            stream.continuation.yield(report)
        }
    }

    var received: [AgentRequest] {
        requests
    }

    nonisolated func states() -> AsyncThrowingStream<AgentState, any Error> {
        stream.stream
    }

    func publish(_ state: AgentState) {
        stream.continuation.yield(state)
    }

    func send(_ request: AgentRequest) async throws {
        requests.append(request)
    }

    func catalog() async throws -> [AgentState.CatalogModel] {
        []
    }

    func releases(of _: String) async throws -> [AgentState.Release] {
        []
    }

    func exportSupervision(password _: String) async throws -> String {
        ""
    }

    nonisolated func timeline(hub _: String, port _: Int, samples _: Bool) -> AsyncThrowingStream<Timeline, any Error> {
        AsyncThrowingStream { _ in }
    }

    func report() async throws -> String {
        ""
    }

    private var trust: AsyncThrowingStream<Void, any Error>.Continuation?
    private var waiting: AsyncThrowingStream<Void, any Error>?

    func requireTrust() {
        let (stream, continuation) = AsyncThrowingStream.makeStream(of: Void.self)
        waiting = stream
        trust = continuation
    }

    func answerTrust(_ error: AgentError? = nil) {
        trust?.finish(throwing: error)
    }

    func plan(_ hubs: [RestoreSelection], operation: DeviceOperation, instruction: @MainActor @Sendable (String) -> Void) async throws -> AgentReply {
        requests.append(.plan(hubs: hubs, operation: operation))
        if let waiting {
            await instruction("Pairing requested")
            for try await _ in waiting {}
        }
        if operation == .revive { return .prepared(hubs) }
        let devices = hubs.flatMap { hub in
            hub.targets.compactMap { target in
                target.ecid.map { AgentState.Planned(hub: hub.hub, port: target.port, ecid: $0) }
            }
        }
        return .plan(AgentState.RestorePlan(devices: devices, options: .init(advanceSetup: false)))
    }

    private(set) var imports: [URL] = []

    func importImage(_ file: URL, progress _: @escaping @Sendable (Int64) -> Void) async throws {
        imports.append(file)
    }
}
