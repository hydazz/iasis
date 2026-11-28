import Foundation

/// Finder uses this undocumented per-user preference for DFU and recovery windows.
nonisolated enum FinderReveal {
    private static let domain = "com.apple.AMPDeviceDiscoveryAgent"
    private static let key = "reveal-devices"

    static var isEnabled: Bool {
        CFPreferencesCopyAppValue(key as CFString, domain as CFString) as? Bool ?? true
    }

    /// Removing the override restores the macOS default.
    static func set(_ enabled: Bool) {
        CFPreferencesSetAppValue(key as CFString, enabled ? nil : kCFBooleanFalse, domain as CFString)
        CFPreferencesAppSynchronize(domain as CFString)
    }
}
