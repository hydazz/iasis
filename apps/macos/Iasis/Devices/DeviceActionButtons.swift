import SwiftUI

/// The Device menu, the toolbar's Actions menu and the context menu list the same actions.
struct DeviceActionButtons: View {
    let browser: DeviceBrowser?
    var contextSelection: Set<Device.ID>?
    /// Only the Device menu registers the shortcuts.
    var shortcuts = true

    var body: some View {
        let ids = contextSelection ?? browser?.selection ?? []
        let devices = browser?.devices(in: ids) ?? []
        let actions = DeviceActions(devices)
        let fullMenu = contextSelection == nil
        let registers = fullMenu && shortcuts

        Section {
            if fullMenu || actions.restore != nil {
                Button("Restore…", systemImage: DeviceSymbol.restore) {
                    browser?.begin(.restore, on: actions.restore)
                }
                .keyboardShortcut(registers ? KeyboardShortcut("r") : nil)
                .disabled(actions.restore == nil)
                Button("Revive", systemImage: DeviceSymbol.revive) {
                    browser?.begin(.revive, on: actions.restore)
                }
                .disabled(actions.restore == nil)
            }
        }
        Section {
            if fullMenu || !actions.dfu.isEmpty {
                Button("Enter DFU", systemImage: DeviceSymbol.dfu) { browser?.model.perform(actions.dfu) }
                    .keyboardShortcut(registers ? KeyboardShortcut("d", modifiers: [.command, .shift]) : nil)
                    .disabled(actions.dfu.isEmpty)
            }
            if fullMenu || !actions.restart.isEmpty {
                Button("Restart", systemImage: DeviceSymbol.restart) { browser?.model.perform(actions.restart) }
                    .keyboardShortcut(registers ? KeyboardShortcut("r", modifiers: [.command, .shift]) : nil)
                    .disabled(actions.restart.isEmpty)
            }
        }
        Section {
            if fullMenu || !actions.advanceSetup.isEmpty {
                Button("Advance Setup", systemImage: DeviceSymbol.advanceSetup) {
                    browser?.model.perform(actions.advanceSetup)
                }
                .disabled(actions.advanceSetup.isEmpty)
            }
        }
    }
}

enum DeviceSymbol {
    static let dfu = "memorychip"
    static let restart = "restart"
    static let revive = "cross.case"
    static let restore = "arrow.counterclockwise"
    static let advanceSetup = "globe"
    static let lan = "rectangle.connected.to.line.below"
    static let download = "arrow.down.circle"
    static let unknown = "questionmark.square.dashed"

    static func system(_ name: String) -> String {
        switch name {
        case "macOS": "laptopcomputer"
        case "iPadOS": "ipad"
        case "iOS": "iphone"
        case "tvOS": "appletv"
        case "watchOS": "applewatch"
        case "visionOS": "vision.pro"
        case "HomePod Software": "homepod"
        default: "doc.zipper"
        }
    }

    static func kind(of name: String) -> String {
        let name = name.lowercased()
        let kinds = [
            ("ipad", "ipad"),
            ("iphone", "iphone"),
            ("macbook", "laptopcomputer"),
            ("mac mini", "macmini"),
            ("mac studio", "macstudio"),
            ("mac pro", "macpro.gen3"),
            ("imac", "desktopcomputer"),
            ("mac", "desktopcomputer"),
            ("homepod mini", "homepodmini"),
            ("homepod", "homepod"),
            ("audioaccessory", "homepod"),
            ("apple tv", "appletv"),
            ("appletv", "appletv"),
            ("apple watch", "applewatch"),
            ("apple vision", "vision.pro"),
        ]
        return kinds.first { name.hasPrefix($0.0) }?.1 ?? unknown
    }
}
