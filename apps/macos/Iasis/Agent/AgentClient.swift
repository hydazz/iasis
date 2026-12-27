import Foundation
import Security

nonisolated protocol AgentService: Sendable {
    /// Yields the current state immediately, then each change until the connection closes.
    func states() -> AsyncThrowingStream<AgentState, any Error>

    func send(_ request: AgentRequest) async throws

    func catalog() async throws -> [AgentState.CatalogModel]

    /// Returns signed releases, newest first.
    func releases(of model: String) async throws -> [AgentState.Release]

    func plan(_ hubs: [RestoreSelection], operation: DeviceOperation, instruction: @MainActor @Sendable (String) -> Void) async throws -> AgentReply

    /// Returns a base64-encoded, password-protected PKCS #12 archive.
    func exportSupervision(password: String) async throws -> String

    func report() async throws -> String
    func timeline(hub: String, port: Int, samples: Bool) -> AsyncThrowingStream<Timeline, any Error>

    /// Reports cumulative bytes sent. The agent validates the archive before returning.
    func importImage(_ file: URL, progress: @escaping @Sendable (Int64) -> Void) async throws
}

nonisolated enum AgentError: LocalizedError {
    case unavailable
    case obsolete
    case skipped(AgentState.Submission)
    case refused(String)

    var errorDescription: String? {
        switch self {
        case .unavailable: "The agent closed the connection."
        case let .skipped(result): result.warnings
        case .obsolete: "The running agent differs from the one included in this copy of Iasis."
        case let .refused(reason): reason
        }
    }
}

/// Each request owns a socket connection, including long-lived watches.
nonisolated struct AgentClient: AgentService {
    var socket: URL = .applicationSupportDirectory.appending(path: "tools.iasis/agent.sock")

    var bundled = false

    func states() -> AsyncThrowingStream<AgentState, any Error> {
        subscribe(.watch) { reply in
            guard case let .state(state) = reply else {
                throw AgentError.refused("The agent sent an unexpected reply to a status request.")
            }
            return state
        }
    }

    func timeline(hub: String, port: Int, samples: Bool) -> AsyncThrowingStream<Timeline, any Error> {
        // 10 seconds at 20 batches per second.
        subscribe(.timeline(hub: hub, port: port, samples: samples), buffering: .bufferingNewest(samples ? 200 : 1)) { reply in
            guard case let .timeline(batch) = reply else {
                throw AgentError.refused("The agent sent an unexpected timeline.")
            }
            return batch
        }
    }

    private func subscribe<Value: Sendable>(
        _ request: AgentRequest,
        buffering: AsyncThrowingStream<Value, any Error>.Continuation.BufferingPolicy = .unbounded,
        decode: @Sendable @escaping (AgentReply) throws -> Value
    ) -> AsyncThrowingStream<Value, any Error> {
        let (values, continuation) = AsyncThrowingStream.makeStream(of: Value.self, bufferingPolicy: buffering)
        let watching = Task { @concurrent in
            do {
                for try await line in try lines(answering: request) {
                    let reply = try AgentReply(line: line)
                    if case let .error(reason) = reply { throw AgentError.refused(reason) }
                    try continuation.yield(decode(reply))
                }
                continuation.finish(throwing: AgentError.unavailable)
            } catch {
                continuation.finish(throwing: error)
            }
        }
        continuation.onTermination = { _ in watching.cancel() }
        return values
    }

    func send(_ request: AgentRequest) async throws {
        let reply = try await answer(to: request)
        switch (request, reply) {
        case let (.restore, .submission(result)):
            if !result.skipped.isEmpty {
                throw AgentError.skipped(result)
            }
        case (.revive, .jobs), (.advanceSetup, .jobs), (.update, .firmwareCurrent), (_, .ok): break
        default: throw AgentError.refused("The agent sent an unexpected command reply.")
        }
    }

    func catalog() async throws -> [AgentState.CatalogModel] {
        guard case let .catalog(models) = try await answer(to: .catalog) else {
            throw AgentError.unavailable
        }
        return models
    }

    func releases(of model: String) async throws -> [AgentState.Release] {
        guard case let .releases(releases) = try await answer(to: .releases(model: model)) else {
            throw AgentError.unavailable
        }
        return releases
    }

    func plan(_ hubs: [RestoreSelection], operation: DeviceOperation, instruction: @MainActor @Sendable (String) -> Void) async throws -> AgentReply {
        try Task.checkCancellation()
        for try await line in try lines(answering: .plan(hubs: hubs, operation: operation)) {
            try Task.checkCancellation()
            let reply = try AgentReply(line: line)
            switch (operation, reply) {
            case let (_, .preparing(message)): await instruction(message)
            case (.restore, .plan), (.revive, .prepared): return reply
            case let (_, .error(reason)): throw AgentError.refused(reason)
            default: throw AgentError.unavailable
            }
        }
        throw AgentError.unavailable
    }

    func exportSupervision(password: String) async throws -> String {
        guard case let .supervision(archive) = try await answer(to: .exportSupervision(password: password)) else {
            throw AgentError.unavailable
        }
        return archive
    }

    func report() async throws -> String {
        guard case let .report(report) = try await answer(to: .report) else {
            throw AgentError.unavailable
        }
        return report
    }

    func importImage(_ file: URL, progress: @escaping @Sendable (Int64) -> Void) async throws {
        let handle = try FileHandle(forReadingFrom: file)
        let bytes = try Int64(handle.seekToEnd())
        try handle.seek(toOffset: 0)
        let request = AgentRequest.importImage(name: file.lastPathComponent, bytes: bytes)
        let reply = try await withCheckedThrowingContinuation { continuation in
            Thread.detachNewThread {
                defer { try? handle.close() }
                continuation.resume(with: Result { try upload(request, from: handle, progress: progress) })
            }
        }
        if case let .error(reason) = reply {
            throw AgentError.refused(reason)
        }
    }

    /// The agent can reply with an error before it has read the entire upload.
    private func upload(_ request: AgentRequest, from file: FileHandle, progress: (Int64) -> Void) throws -> AgentReply {
        let descriptor = try connect()
        defer { close(descriptor) }
        let message = try request.line()
        var sent: Int64 = 0
        let transmission = Result {
            guard write(message, to: descriptor) else { return }
            while sent < request.payload {
                let remaining = Int(min(request.payload - sent, 1 << 20))
                guard let chunk = try file.read(upToCount: remaining), !chunk.isEmpty, write(chunk, to: descriptor) else { break }
                sent += Int64(chunk.count)
                if sent % (32 << 20) == 0 || sent == request.payload {
                    progress(sent)
                }
            }
        }
        shutdown(descriptor, SHUT_WR)
        var line = Data()
        var byte: UInt8 = 0
        while read(descriptor, &byte, 1) == 1, byte != 0x0A {
            line.append(byte)
        }
        guard !line.isEmpty else {
            try transmission.get()
            throw AgentError.unavailable
        }
        let answer = try AgentReply(line: line)
        if case .error = answer {
            return answer
        }
        try transmission.get()
        guard sent == request.payload else {
            throw AgentError.refused("The upload ended before the whole image reached the agent.")
        }
        return answer
    }

    private func write(_ data: Data, to descriptor: Int32) -> Bool {
        data.withUnsafeBytes { buffer in
            var offset = 0
            while offset < buffer.count {
                let count = Darwin.write(descriptor, buffer.baseAddress! + offset, buffer.count - offset)
                guard count > 0 else { return false }
                offset += count
            }
            return true
        }
    }

    private func answer(to request: AgentRequest) async throws -> AgentReply {
        for try await line in try lines(answering: request) {
            let reply = try AgentReply(line: line)
            if case let .error(reason) = reply {
                throw AgentError.refused(reason)
            }
            return reply
        }
        throw AgentError.unavailable
    }

    /// Read on a dedicated thread. FileHandle.bytes can buffer a complete watch update indefinitely.
    private func lines(answering request: AgentRequest) throws -> AsyncThrowingStream<Data, any Error> {
        let message = try request.line()
        let descriptor = try connect()
        guard write(message, to: descriptor) else {
            let failure = Self.socketError()
            close(descriptor)
            throw failure
        }
        let (lines, continuation) = AsyncThrowingStream.makeStream(of: Data.self)
        // Wake the blocked reader so it can close its own descriptor.
        continuation.onTermination = { _ in shutdown(descriptor, SHUT_RDWR) }
        Thread.detachNewThread {
            defer { close(descriptor) }
            var pending = Data()
            var buffer = [UInt8](repeating: 0, count: 1 << 16)
            while true {
                let count = read(descriptor, &buffer, buffer.count)
                guard count > 0 else {
                    if count < 0, errno == EINTR {
                        continue
                    }
                    if count < 0 {
                        continuation.finish(throwing: Self.socketError())
                    } else {
                        continuation.finish()
                    }
                    return
                }
                // A report can be many reads long, so search each read once.
                var unread = buffer[..<count]
                while let end = unread.firstIndex(of: 0x0A) {
                    pending.append(contentsOf: unread[..<end])
                    continuation.yield(pending)
                    pending = Data()
                    unread = unread[(end + 1)...]
                }
                pending.append(contentsOf: unread)
            }
        }
        return lines
    }

    private func connect() throws -> Int32 {
        let descriptor = Darwin.socket(AF_UNIX, SOCK_STREAM, 0)
        guard descriptor >= 0 else { throw Self.socketError() }
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let path = Array(socket.path(percentEncoded: false).utf8)
        // sun_path also needs room for the null terminator.
        guard path.count < MemoryLayout.size(ofValue: address.sun_path) else {
            close(descriptor)
            throw POSIXError(.ENAMETOOLONG)
        }
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: path) }
        let connected = withUnsafePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.connect(descriptor, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        do {
            guard connected == 0 else { throw Self.socketError() }
            var on: Int32 = 1
            guard setsockopt(descriptor, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout.size(ofValue: on))) == 0 else {
                throw Self.socketError()
            }
            if bundled {
                try Self.checkBundledPeer(descriptor)
            }
            return descriptor
        } catch {
            close(descriptor)
            throw error
        }
    }

    private static func socketError() -> POSIXError {
        POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
    }

    private static let builds = Result {
        guard let file = Bundle.main.url(forResource: "AgentUUIDs", withExtension: nil) else {
            throw CocoaError(.fileNoSuchFile, userInfo: [NSFilePathErrorKey: "AgentUUIDs"])
        }
        let ids = try String(contentsOf: file, encoding: .utf8).split(whereSeparator: \.isWhitespace)
            .compactMap { UUID(uuidString: String($0)) }
        guard !ids.isEmpty else { throw CocoaError(.fileReadCorruptFile) }
        return Set(ids)
    }

    /// The kernel retains the peer executable's UUID even after the app on disk is replaced.
    private static func checkBundledPeer(_ descriptor: Int32) throws {
        var uuid = UUID().uuid
        var size = socklen_t(MemoryLayout.size(ofValue: uuid))
        guard getsockopt(descriptor, SOL_LOCAL, LOCAL_PEERUUID, &uuid, &size) == 0 else { throw socketError() }
        guard try !builds.get().contains(UUID(uuid: uuid)) else { return }
        var token = audit_token_t()
        size = socklen_t(MemoryLayout.size(ofValue: token))
        guard getsockopt(descriptor, SOL_LOCAL, LOCAL_PEERTOKEN, &token, &size) == 0 else { throw socketError() }
        guard let peer = SecTaskCreateWithAuditToken(nil, token),
              SecTaskCopySigningIdentifier(peer, nil) as String? == "iasisd"
        else {
            throw AgentError.refused("Another program is listening on the agent socket.")
        }
        throw AgentError.obsolete
    }
}
