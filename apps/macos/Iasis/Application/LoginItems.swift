import CryptoKit
import OSLog
import Security
import ServiceManagement

enum OpenAtLogin {
    static var isEnabled: Bool {
        SMAppService.mainApp.status == .enabled
    }

    static func set(_ enabled: Bool) {
        do {
            if enabled {
                try SMAppService.mainApp.register()
            } else {
                try SMAppService.mainApp.unregister()
            }
        } catch {
            Log.agent.error("Couldn't change Open at Login. \(error.localizedDescription, privacy: .public)")
        }
    }
}

protocol SharingService {
    var status: SMAppService.Status { get }
    func reconcileRegistration() async throws
}

struct BundledHelper: SharingService {
    static let agent = BundledHelper("tools.iasis.daemon.plist", kind: .agent, program: "iasisd")
    static let gateway = BundledHelper("tools.iasis.gateway.plist", kind: .daemon, program: "iasis-gateway")

    private enum Kind {
        case agent
        case daemon
    }

    private let plist: URL
    private let program: URL
    private let service: SMAppService
    private let revisionKey: String

    private init(_ name: String, kind: Kind, program: String) {
        let contents = Bundle.main.bundleURL.appending(path: "Contents")
        switch kind {
        case .agent:
            service = .agent(plistName: name)
            plist = contents.appending(path: "Library/LaunchAgents/\(name)")
        case .daemon:
            service = .daemon(plistName: name)
            plist = contents.appending(path: "Library/LaunchDaemons/\(name)")
        }
        self.program = contents.appending(path: "Helpers/\(program)")
        revisionKey = "registeredRevision.\(name)"
    }

    var isBundled: Bool {
        FileManager.default.fileExists(atPath: plist.path(percentEncoded: false))
    }

    var status: SMAppService.Status {
        service.status
    }

    func reconcileRegistration() async throws {
        switch status {
        case .notRegistered, .notFound:
            try register(revision: bundledRevision())
        case .enabled:
            let revision = try bundledRevision()
            guard UserDefaults.standard.data(forKey: revisionKey) != revision else { return }
            try await service.unregister()
            // ServiceManagement can briefly return EPERM after unregister() returns.
            for delay in [Duration.milliseconds(250), .seconds(1), .seconds(4)] {
                do {
                    try register(revision: revision)
                    return
                } catch let error as NSError {
                    guard error.domain == SMAppServiceErrorDomain, error.code == Int(EPERM), status == .notRegistered else {
                        throw error
                    }
                }
                try await Task.sleep(for: delay)
                guard status == .notRegistered else { return }
            }
            try register(revision: revision)
        case .requiresApproval:
            break
        @unknown default:
            throw CocoaError(.featureUnsupported)
        }
    }

    private func register(revision: Data) throws {
        do {
            try service.register()
        } catch {
            guard status == .requiresApproval else { throw error }
        }
        UserDefaults.standard.set(revision, forKey: revisionKey)
    }

    /// A replacement app may contain a different helper or launchd plist at the same path.
    private func bundledRevision() throws -> Data {
        var code: SecStaticCode?
        var info: CFDictionary?
        guard SecStaticCodeCreateWithPath(program as CFURL, [], &code) == errSecSuccess, let code,
              SecCodeCopySigningInformation(code, [], &info) == errSecSuccess,
              let hash = (info as? [String: Any])?[kSecCodeInfoUnique as String] as? Data
        else { throw CocoaError(.fileReadCorruptFile, userInfo: [NSFilePathErrorKey: program.path]) }
        return try Data(SHA256.hash(data: hash + Data(contentsOf: plist)))
    }
}
