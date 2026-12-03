import Foundation

nonisolated protocol AgentService: Sendable {
    /// Yields the current state immediately, then each change until the connection closes.
    func states() -> AsyncThrowingStream<AgentState, any Error>

    func send(_ request: AgentRequest) async throws

    func catalog() async throws -> [AgentState.CatalogModel]

    /// Returns signed releases, newest first.
    func releases(of model: String) async throws -> [AgentState.Release]

    func plan(_ hubs: [RestoreSelection]) async throws -> [AgentState.Planned]

    /// Returns a base64-encoded, password-protected PKCS #12 archive.
    func exportSupervision(password: String) async throws -> String

    func report() async throws -> String

    /// Reports cumulative bytes sent. The agent validates the archive before returning.
    func importImage(_ file: URL, progress: @escaping @Sendable (Int64) -> Void) async throws
}

nonisolated enum AgentError: LocalizedError {
    case unavailable
    case nothingToRestore
    case refused(String)

    var errorDescription: String? {
        switch self {
        case .unavailable: "The Iasis agent is not running."
        case .nothingToRestore: "None of the selected devices is available."
        case let .refused(reason): reason
        }
    }
}

/// Each request owns a socket connection, including long-lived watches.
nonisolated struct AgentClient: AgentService {
    var socket: URL = .applicationSupportDirectory.appending(path: "com.hydaz.Iasis/agent.sock")

    func states() -> AsyncThrowingStream<AgentState, any Error> {
        let (states, continuation) = AsyncThrowingStream.makeStream(of: AgentState.self)
        let watching = Task {
            do {
                for try await line in try lines(answering: .watch) {
                    if case let .state(state) = try AgentReply(line: line) {
                        continuation.yield(state)
                    }
                }
                continuation.finish()
            } catch {
                continuation.finish(throwing: error)
            }
        }
        continuation.onTermination = { _ in watching.cancel() }
        return states
    }

    func send(_ request: AgentRequest) async throws {
        let reply = try await answer(to: request)
        if case .restore = request, case .jobs([]) = reply {
            throw AgentError.nothingToRestore
        }
        switch reply {
        case .ok, .jobs: break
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

    func plan(_ hubs: [RestoreSelection]) async throws -> [AgentState.Planned] {
        guard case let .plan(planned) = try await answer(to: .plan(hubs: hubs)) else {
            throw AgentError.unavailable
        }
        return planned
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
        // Convert a write to a closed socket into an error instead of a SIGPIPE.
        var on: Int32 = 1
        setsockopt(descriptor, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))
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
        let descriptor = try connect()
        let message = try request.line()
        guard write(message, to: descriptor) else {
            close(descriptor)
            throw AgentError.unavailable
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
                    continuation.finish()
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
        guard descriptor >= 0 else {
            throw AgentError.unavailable
        }
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let path = Array(socket.path(percentEncoded: false).utf8)
        // sun_path also needs room for the null terminator.
        guard path.count < MemoryLayout.size(ofValue: address.sun_path) else {
            close(descriptor)
            throw AgentError.unavailable
        }
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: path) }
        let connected = withUnsafePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.connect(descriptor, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard connected == 0 else {
            close(descriptor)
            throw AgentError.unavailable
        }
        return descriptor
    }
}
