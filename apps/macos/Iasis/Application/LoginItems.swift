import OSLog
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
