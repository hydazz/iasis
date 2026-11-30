import CryptoKit
import OSLog
import Security
import ServiceManagement

/// Archive builds bundle a launch agent. Development builds use an existing agent.
enum BundledAgent {
    private static let plist = "com.hydaz.Iasis.agent.plist"
    private static let service = SMAppService.agent(plistName: plist)

    static let isBundled = FileManager.default.fileExists(
        atPath: Bundle.main.bundleURL.appending(path: "Contents/Library/LaunchAgents/\(plist)").path(percentEncoded: false)
    )

    static var needsApproval: Bool {
        isBundled && service.status == .requiresApproval
    }

    static func register() {
        switch service.status {
        case .notRegistered, .notFound:
            do {
                try service.register()
            } catch {
                Log.agent.error("Couldn't register the background agent. \(error.localizedDescription, privacy: .public)")
            }
        default:
            break
        }
    }

    static func restart() async {
        do {
            try await service.unregister()
        } catch {
            Log.agent.error("Couldn't unregister the background agent. \(error.localizedDescription, privacy: .public)")
        }
        register()
    }
}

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
    var needsUpdate: Bool { get }
    func register() throws
    func update() async throws
}

final class BundledSharingService: SharingService {
    private static let plist = "com.hydaz.Iasis.network.plist"
    private let service = SMAppService.daemon(plistName: plist)
    private let revisionKey = "registeredSharingServiceRevision"
    private lazy var revision = Result { try Self.installedRevision() }

    var status: SMAppService.Status {
        service.status
    }

    var needsUpdate: Bool {
        guard status == .enabled else { return false }
        guard let installed = try? revision.get() else { return true }
        return UserDefaults.standard.data(forKey: revisionKey) != installed
    }

    func register() throws {
        do {
            try service.register()
        } catch {
            guard status == .requiresApproval else { throw error }
        }
        if let installed = try? revision.get() {
            UserDefaults.standard.set(installed, forKey: revisionKey)
        }
    }

    func update() async throws {
        _ = try revision.get()
        guard status == .enabled else { return }
        try await service.unregister()
        // ServiceManagement can briefly return EPERM after unregister() returns.
        for delay in [Duration.milliseconds(250), .seconds(1), .seconds(4)] {
            do {
                try register()
                return
            } catch let error as NSError {
                guard error.domain == SMAppServiceErrorDomain, error.code == Int(EPERM), status == .notRegistered else {
                    throw error
                }
            }
            try await Task.sleep(for: delay)
            guard status == .notRegistered else { return }
        }
        try register()
    }

    private static func installedRevision() throws -> Data {
        let contents = Bundle.main.bundleURL.appending(path: "Contents")
        let plist = try Data(contentsOf: contents.appending(path: "Library/LaunchDaemons/\(Self.plist)"))
        let program = contents.appending(path: "Helpers/iasis-gateway")
        var code: SecStaticCode?
        var info: CFDictionary?
        guard SecStaticCodeCreateWithPath(program as CFURL, [], &code) == errSecSuccess, let code,
              SecCodeCopySigningInformation(code, [], &info) == errSecSuccess,
              let hash = (info as? [String: Any])?[kSecCodeInfoUnique as String] as? Data
        else { throw CocoaError(.fileReadCorruptFile, userInfo: [NSFilePathErrorKey: program.path]) }
        return Data(SHA256.hash(data: hash + plist))
    }
}

enum SharingApproval: Equatable {
    case required
    case failed(String)

    init?(_ service: any SharingService) {
        var status = service.status
        var failure: String?
        if status == .notRegistered || status == .notFound {
            do {
                try service.register()
            } catch {
                failure = error.localizedDescription
            }
            status = service.status
        }
        switch status {
        case .enabled: return nil
        case .requiresApproval: self = .required
        default: self = .failed(failure ?? "macOS could not find the registered service.")
        }
    }
}
